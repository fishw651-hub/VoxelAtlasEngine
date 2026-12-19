use eframe::egui;
use std::collections::BTreeMap;
use uuid::Uuid;

pub(crate) const ROOTS: &[&str] = &[
    "advancement",
    "attribute",
    "bossbar",
    "clear",
    "clone",
    "damage",
    "data",
    "datapack",
    "debug",
    "defaultgamemode",
    "difficulty",
    "effect",
    "enchant",
    "execute",
    "experience",
    "fill",
    "fillbiome",
    "forceload",
    "function",
    "gamemode",
    "gamerule",
    "give",
    "help",
    "item",
    "kill",
    "list",
    "locate",
    "loot",
    "me",
    "msg",
    "particle",
    "playsound",
    "recipe",
    "ride",
    "say",
    "schedule",
    "scoreboard",
    "seed",
    "setblock",
    "setworldspawn",
    "spawnpoint",
    "spectate",
    "spreadplayers",
    "stopsound",
    "summon",
    "tag",
    "team",
    "teammsg",
    "teleport",
    "tell",
    "tellraw",
    "time",
    "title",
    "tp",
    "trigger",
    "w",
    "weather",
    "whitelist",
    "worldborder",
    "xp",
];

const KEYWORDS: &[&str] = &[
    "if", "unless", "as", "at", "foreach", "repeat", "wait", "message", "sound",
];

pub struct Diagnostic {
    pub line: usize,
    pub message: String,
    pub suggestion: Option<String>,
}

#[derive(Default)]
pub struct Compiled {
    pub files: BTreeMap<String, String>,
    pub diagnostics: Vec<Diagnostic>,
}

struct Compiler {
    root: String,
    output: Compiled,
    helper: usize,
}

impl Compiler {
    fn helper(&mut self, code: Vec<String>) -> String {
        self.helper += 1;
        let name = format!("{}/generated/{}", self.root, self.helper);
        self.output
            .files
            .insert(name.clone(), format!("{}\n", code.join("\n")));
        name
    }

    fn diagnostic(&mut self, line: usize, message: impl Into<String>, suggestion: Option<String>) {
        self.output.diagnostics.push(Diagnostic {
            line,
            message: message.into(),
            suggestion,
        });
    }

    fn block(
        &mut self,
        lines: &[&str],
        index: &mut usize,
        inside: bool,
        depth: usize,
    ) -> Vec<String> {
        if depth > 64 {
            self.diagnostic(*index, "控制块与延迟的嵌套不能超过 64 层", None);
            *index = lines.len();
            return Vec::new();
        }
        let mut output = Vec::new();
        while *index < lines.len() {
            let line_number = *index + 1;
            let line = lines[*index].trim();
            *index += 1;
            if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
                continue;
            }
            if line == "}" {
                if inside {
                    return output;
                }
                self.diagnostic(line_number, "没有对应的左花括号", None);
                continue;
            }
            if let Some(head) = line.strip_suffix('{').map(str::trim) {
                let nested = self.block(lines, index, true, depth + 1);
                if !matches!(
                    head.split_whitespace().next(),
                    Some("if" | "unless" | "as" | "at" | "foreach" | "repeat" | "wait")
                ) {
                    self.diagnostic(
                        line_number,
                        "代码块使用 if、unless、as、at、foreach 或 repeat",
                        None,
                    );
                    continue;
                }
                let helper = self.helper(nested);
                let command = match head.split_once(' ') {
                    Some((keyword, value)) => (keyword, value.trim()),
                    None => {
                        self.diagnostic(line_number, "代码块缺少参数", None);
                        continue;
                    }
                };
                let compiled = match command {
                    ("if", condition) | ("unless", condition) if valid_condition(condition) => {
                        Some(format!(
                            "execute {} {} run function voxel_atlas:{helper}",
                            command.0, condition
                        ))
                    }
                    ("as", selector) if valid_selector(selector) => Some(format!(
                        "execute as {selector} run function voxel_atlas:{helper}"
                    )),
                    ("at", selector) if valid_selector(selector) => Some(format!(
                        "execute at {selector} run function voxel_atlas:{helper}"
                    )),
                    ("foreach", selector) if valid_selector(selector) => Some(format!(
                        "execute as {selector} at @s run function voxel_atlas:{helper}"
                    )),
                    ("repeat", count) => match count.parse::<usize>() {
                        Ok(count) if (1..=64).contains(&count) => {
                            output.extend(std::iter::repeat_n(
                                format!("function voxel_atlas:{helper}"),
                                count,
                            ));
                            None
                        }
                        _ => {
                            self.diagnostic(line_number, "repeat 次数必须是 1 到 64", None);
                            None
                        }
                    },
                    ("wait", ticks) => match ticks.parse::<u32>() {
                        Ok(ticks) if (1..=72_000).contains(&ticks) => {
                            output.push(format!(
                                "schedule function voxel_atlas:{helper} {ticks}t append"
                            ));
                            None
                        }
                        _ => {
                            self.diagnostic(
                                line_number,
                                "wait tick 数必须是 1 到 72000 的整数",
                                None,
                            );
                            None
                        }
                    },
                    ("if" | "unless", _) => {
                        self.diagnostic(line_number, "execute 条件语法无效", None);
                        None
                    }
                    ("as" | "at" | "foreach", _) => {
                        self.diagnostic(line_number, "目标选择器无效", None);
                        None
                    }
                    _ => None,
                };
                if let Some(command) = compiled {
                    output.push(command);
                }
                continue;
            }
            if let Some(ticks) = line.strip_prefix("wait ") {
                match ticks.parse::<u32>() {
                    Ok(ticks) if (1..=72_000).contains(&ticks) => {
                        let nested = self.block(lines, index, inside, depth + 1);
                        let helper = self.helper(nested);
                        output.push(format!(
                            "schedule function voxel_atlas:{helper} {ticks}t append"
                        ));
                        return output;
                    }
                    _ => self.diagnostic(line_number, "wait tick 数必须是 1 到 72000 的整数", None),
                }
                continue;
            }
            if let Some(message) = line.strip_prefix("message ") {
                let Some((target, text)) = message.split_once(char::is_whitespace) else {
                    self.diagnostic(line_number, "用法：message <目标> <文字>", None);
                    continue;
                };
                if !valid_selector(target) {
                    self.diagnostic(line_number, "message 目标选择器无效", None);
                    continue;
                }
                let message = text.trim().trim_matches('"');
                let text = serde_json::to_string(message).unwrap_or_else(|_| "\"\"".into());
                output.push(format!("tellraw {target} {{\"text\":{text}}}"));
                continue;
            }
            if let Some(sound) = line.strip_prefix("sound ") {
                let mut parts = sound.splitn(3, char::is_whitespace);
                let id = parts.next().unwrap_or_default();
                let target = parts.next().unwrap_or("@a").trim();
                let volume = parts.next().map(str::trim).unwrap_or("1 1");
                if !crate::project::valid_identifier(id) || !valid_selector(target) {
                    self.diagnostic(line_number, "sound 需要有效的声音 ID 和目标选择器", None);
                    continue;
                }
                output.push(format!("playsound {id} master {target} ~ ~ ~ {volume}"));
                continue;
            }
            let command = line.strip_prefix('/').unwrap_or(line);
            let root = command.split_whitespace().next().unwrap_or_default();
            if !ROOTS.contains(&root) {
                let suggestion = ROOTS
                    .iter()
                    .copied()
                    .filter(|candidate| distance(root, candidate) <= 2)
                    .min_by_key(|candidate| distance(root, candidate))
                    .map(|candidate| candidate.to_string());
                self.diagnostic(
                    line_number,
                    format!("未知的 Java 1.19.4 命令：{root}"),
                    suggestion,
                );
            }
            output.push(command.to_owned());
        }
        if inside {
            self.diagnostic(lines.len(), "代码块缺少右花括号", None);
        }
        output
    }
}

pub fn compile(id: Uuid, source: &str) -> Compiled {
    compile_at(&format!("scripts/{id}"), source)
}

pub fn compile_at(root: &str, source: &str) -> Compiled {
    let mut compiler = Compiler {
        root: root.to_owned(),
        output: Compiled::default(),
        helper: 0,
    };
    let lines: Vec<_> = source.lines().collect();
    let mut index = 0;
    let body = compiler.block(&lines, &mut index, false, 0);
    compiler
        .output
        .files
        .insert(format!("{root}/main"), format!("{}\n", body.join("\n")));
    compiler.output
}

pub fn valid_selector(selector: &str) -> bool {
    if let Some(prefix) = selector.get(..2) {
        if matches!(prefix, "@s" | "@a" | "@e" | "@p" | "@r") {
            let options = &selector[2..];
            return options.is_empty() || options.starts_with('[') && options.ends_with(']');
        }
    }
    !selector.is_empty()
        && selector
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_.-".contains(&byte))
}

fn valid_condition(condition: &str) -> bool {
    [
        "entity ",
        "block ",
        "blocks ",
        "data ",
        "predicate ",
        "score ",
        "loaded ",
        "dimension ",
    ]
    .iter()
    .any(|prefix| condition.starts_with(prefix))
        && !condition.chars().any(char::is_control)
}

fn distance(left: &str, right: &str) -> usize {
    let mut row: Vec<_> = (0..=right.len()).collect();
    for (i, a) in left.bytes().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, b) in right.bytes().enumerate() {
            let previous = row[j + 1];
            row[j + 1] = (row[j + 1] + 1)
                .min(row[j] + 1)
                .min(diagonal + usize::from(a != b));
            diagonal = previous;
        }
    }
    *row.last().unwrap_or(&usize::MAX)
}

pub fn completions(prefix: &str) -> Vec<&'static str> {
    let prefix = prefix.trim_start_matches('/').to_lowercase();
    let candidates = ROOTS.iter().chain(KEYWORDS.iter());
    candidates
        .copied()
        .filter(|candidate| candidate.starts_with(&prefix))
        .take(12)
        .collect()
}

pub fn correct_command(source: &mut String, line_number: usize, suggestion: &str) -> bool {
    if !ROOTS.contains(&suggestion) {
        return false;
    }
    let had_trailing_newline = source.ends_with('\n');
    let mut lines: Vec<String> = source.lines().map(str::to_owned).collect();
    let Some(line) = lines.get_mut(line_number.saturating_sub(1)) else {
        return false;
    };
    let indent_len = line.len() - line.trim_start().len();
    let indent = &line[..indent_len];
    let command = line[indent_len..]
        .strip_prefix('/')
        .unwrap_or(&line[indent_len..]);
    let command_end = command.find(char::is_whitespace).unwrap_or(command.len());
    if command
        .get(..command_end)
        .is_none_or(|root| root == suggestion)
    {
        return false;
    }
    let suffix = &command[command_end..];
    let slash = if line[indent_len..].starts_with('/') {
        "/"
    } else {
        ""
    };
    *line = format!("{indent}{slash}{suggestion}{suffix}");
    *source = lines.join("\n");
    if had_trailing_newline {
        source.push('\n');
    }
    true
}

pub fn highlight(job: &mut egui::text::LayoutJob, text: &str, font: egui::FontId) {
    for word in text.split_inclusive(char::is_whitespace) {
        let trimmed = word.trim();
        let color = if trimmed.starts_with('#') || trimmed.starts_with("//") {
            egui::Color32::from_rgb(125, 153, 132)
        } else if ROOTS.contains(&trimmed.trim_start_matches('/')) {
            egui::Color32::from_rgb(136, 193, 255)
        } else if KEYWORDS.contains(&trimmed) {
            egui::Color32::from_rgb(214, 166, 113)
        } else if trimmed.starts_with('@') {
            egui::Color32::from_rgb(194, 150, 228)
        } else if trimmed.starts_with("minecraft:") {
            egui::Color32::from_rgb(168, 209, 142)
        } else {
            egui::Color32::from_rgb(224, 231, 219)
        };
        job.append(
            word,
            0.,
            egui::TextFormat {
                font_id: font.clone(),
                color,
                ..Default::default()
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_full_execute_commands_and_compiles_blocks() {
        let id = Uuid::new_v4();
        let compiled = compile(
            id,
            "execute as @e[type=minecraft:pig] at @s run say hi\nif entity @s {\nmessage @s \"hello\"\n}\n",
        );
        let root = compiled.files.get(&format!("scripts/{id}/main")).unwrap();
        assert!(root.contains("execute as @e[type=minecraft:pig] at @s run say hi"));
        assert!(root.contains("execute if entity @s run function"));
        assert!(compiled
            .files
            .values()
            .any(|body| body.contains("tellraw @s")));
        assert!(compiled.diagnostics.is_empty());
    }

    #[test]
    fn suggests_corrections_for_unknown_command_roots() {
        let compiled = compile(Uuid::new_v4(), "exectue as @s run say hello");
        assert_eq!(
            compiled.diagnostics[0].suggestion.as_deref(),
            Some("execute")
        );
        assert!(completions("exe").contains(&"execute"));
    }

    #[test]
    fn corrects_a_command_root_without_changing_its_arguments() {
        let mut source = "  /exectue as @s run say hello\n".to_owned();
        assert!(correct_command(&mut source, 1, "execute"));
        assert_eq!(source, "  /execute as @s run say hello\n");
        assert!(!correct_command(&mut source, 1, "execute"));
    }

    #[test]
    fn compiles_wait_blocks_as_delayed_functions() {
        let id = Uuid::new_v4();
        let compiled = compile(id, "wait 20 {\nsay later\n}\nsay now");
        let root = compiled.files.get(&format!("scripts/{id}/main")).unwrap();
        assert!(root.contains("schedule function voxel_atlas:scripts/"));
        assert!(root.contains("20t append"));
        assert!(compiled
            .files
            .values()
            .any(|body| body.contains("say later")));
        assert!(root.contains("say now"));
        assert!(compiled.diagnostics.is_empty());
    }
}
