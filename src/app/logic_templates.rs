use super::*;
use anyhow::Context as _;
use project::{LogicGraph, LogicKind as K, LogicNode, StoryTrigger};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Template {
    Door,
    Guard,
    Scene,
}

#[derive(Clone)]
pub(super) struct Form {
    template: Template,
    name: String,
    region: Option<Uuid>,
    story: Option<Uuid>,
    creature: Option<Uuid>,
    animation: Option<Uuid>,
    door: Pos,
    key: String,
    prompt: String,
    error: Option<String>,
}

pub(super) fn menu(ui: &mut Ui, form: &mut Option<Form>, position: Pos) {
    for (template, label) in [
        (Template::Door, "钥匙开门"),
        (Template::Guard, "门卫对话"),
        (Template::Scene, "区域演出"),
    ] {
        if ui.button(label).clicked() {
            *form = Some(Form {
                template,
                name: label.into(),
                region: None,
                story: None,
                creature: None,
                animation: None,
                door: position,
                key: "minecraft:tripwire_hook".into(),
                prompt: "你需要钥匙才能打开这扇门。".into(),
                error: None,
            });
            ui.close_menu();
        }
    }
}

impl Form {
    pub(super) fn draw(&mut self, ui: &mut Ui, meta: &Meta) -> (bool, bool) {
        let mut submit = false;
        let mut close = false;
        Frame::new()
            .fill(PANEL)
            .inner_margin(Margin::same(10))
            .show(ui, |ui| {
                ui.strong(&self.name);
                let entries = |kind| {
                    meta.entries
                        .iter()
                        .filter(|entry| entry.kind == kind)
                        .map(|entry| (entry.id, project::plain(&entry.name)))
                        .collect::<Vec<_>>()
                };
                let stories = || {
                    meta.stories
                        .iter()
                        .map(|node| (node.id, project::plain(&node.name)))
                        .collect::<Vec<_>>()
                };
                let mut select =
                    |label, selected: &mut Option<Uuid>, choices: Vec<(Uuid, String)>| {
                        ui.horizontal(|ui| {
                            ui.label(label);
                            logic_editor::resource_picker(ui, ("模板", label), selected, &choices);
                        });
                    };
                match self.template {
                    Template::Door => {
                        select("触发区域", &mut self.region, entries(Kind::Region));
                        ui.horizontal(|ui| {
                            ui.label("门的坐标（任意一半）");
                            for axis in &mut self.door {
                                ui.add(egui::DragValue::new(axis));
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.label("原版钥匙 ID");
                            ui.text_edit_singleline(&mut self.key);
                        });
                        ui.horizontal(|ui| {
                            ui.label("没有钥匙时的提示");
                            ui.text_edit_singleline(&mut self.prompt);
                        });
                    }
                    Template::Guard => {
                        select("门卫", &mut self.creature, entries(Kind::Creature));
                        select("剧情内容", &mut self.story, stories());
                        ui.label("将此剧情绑定到门卫，使用右键交互触发。");
                    }
                    Template::Scene => {
                        select("触发区域", &mut self.region, entries(Kind::Region));
                        select("动画文件", &mut self.animation, entries(Kind::Animation));
                    }
                }
                if let Some(error) = &self.error {
                    ui.colored_label(RED, error);
                }
                ui.horizontal(|ui| {
                    submit = ui
                        .button(if self.template == Template::Guard {
                            "绑定并打开剧情"
                        } else {
                            "生成节点"
                        })
                        .clicked();
                    close = ui.button("取消").clicked();
                });
            });
        (submit, close)
    }

    pub(super) fn apply(
        &self,
        editor: &mut Editor,
        graph_id: Uuid,
    ) -> Result<navigation::Location> {
        let meta = &mut editor.doc.meta;
        if self.template == Template::Guard {
            let actor = self.creature.context("请选择门卫")?;
            let story_id = self.story.context("请选择剧情内容")?;
            let index = meta
                .stories
                .iter()
                .position(|story| story.id == story_id)
                .context("剧情内容已删除")?;
            let entry = meta
                .entry_mut(actor)
                .filter(|entry| entry.kind == Kind::Creature)
                .context("门卫已删除")?;
            entry.creature.set_story_trigger(StoryTrigger::Interact);
            meta.stories[index].actor = Some(actor);
            return Ok(navigation::Location::Story(Some(story_id)));
        }

        let region = self
            .region
            .and_then(|id| meta.entry(id))
            .filter(|entry| entry.kind == Kind::Region)
            .context("请选择触发区域")?
            .id;
        let mut nodes = LogicGraph::default();
        let input = nodes.add(K::Enter);
        if self.template == Template::Scene {
            let animation = self
                .animation
                .and_then(|id| meta.entry(id))
                .filter(|entry| entry.kind == Kind::Animation)
                .context("请选择动画文件")?
                .id;
            let action = nodes.add(K::Animation);
            nodes.nodes[0].reference = Some(region);
            nodes.nodes[0].next = Some(action);
            nodes.nodes[1].reference = Some(animation);
        } else {
            let key = self.key.trim();
            ensure!(
                key.strip_prefix("minecraft:")
                    .is_some_and(|key| project::vanilla_items().any(|item| item == key)),
                "请输入有效的原版钥匙物品 ID"
            );
            let doors = open_door(editor, self.door)?;
            let condition = nodes.add(K::If);
            let bottom = nodes.add(K::SetBlock);
            let top = nodes.add(K::SetBlock);
            let hint = nodes.add(K::Chat);
            nodes.nodes[0].reference = Some(region);
            nodes.nodes[0].next = Some(condition);
            nodes.nodes[1].args[1] = format!("@s[nbt={{Inventory:[{{id:\"{key}\"}}]}}]");
            nodes.nodes[1].next = Some(bottom);
            nodes.nodes[1].other = Some(hint);
            nodes.nodes[2].next = Some(top);
            for ((position, block), node) in doors.into_iter().zip(&mut nodes.nodes[2..4]) {
                let [x, y, z] = position;
                node.args = vec![format!("{x} {y} {z}"), block];
            }
            nodes.nodes[4].args[1].clone_from(&self.prompt);
        }
        let graph = &mut editor
            .doc
            .meta
            .entry_mut(graph_id)
            .context("逻辑图已删除")?
            .logic;
        ensure!(
            graph.nodes.len() + nodes.nodes.len() <= 256,
            "逻辑图无法再容纳此模板的节点"
        );
        let bottom = graph
            .nodes
            .iter()
            .map(|node| node.position[1] + 88.)
            .fold(52., f32::max);
        graph
            .nodes
            .extend(nodes.nodes.into_iter().map(|mut node: LogicNode| {
                node.position[1] += bottom - 52.;
                node
            }));
        Ok(navigation::Location::Logic(graph_id, Some(input)))
    }

    pub(super) fn error(&mut self, error: anyhow::Error) {
        self.error = Some(format!("{error:#}"));
    }
}

fn open_door(editor: &mut Editor, mut position: Pos) -> Result<[(Pos, String); 2]> {
    let world = &editor.doc.world;
    let current = world.block_owned(position)?;
    let id = minecraft::block_name(&current);
    ensure!(id.ends_with("_door"), "该坐标没有门，请先在地图放置一扇门");
    if current.contains("half=upper") {
        position[1] -= 1;
    }
    let above = [position[0], position[1] + 1, position[2]];
    let bottom = world.block_owned(position)?;
    let top = world.block_owned(above)?;
    ensure!(
        minecraft::block_name(&bottom) == id && minecraft::block_name(&top) == id,
        "这里需要一扇两格完整的门"
    );
    Ok([
        (position, bottom.replace("open=false", "open=true")),
        (above, top.replace("open=false", "open=true")),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn door_template_exports_both_branches_and_trace_only_in_play_copy() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let store = Store::new(temp.path().join("projects"))?;
        let meta = store.create(
            Details {
                name: "Gate".into(),
                ..Default::default()
            },
            &Cover::Keep,
        )?;
        let mut editor = Editor::new(store.open(meta)?);
        let region = Entry::new(Kind::Region, "Gate region", "");
        let region_id = region.id;
        let graph = Entry::new(Kind::Script, "Gate logic", "");
        let graph_id = graph.id;
        editor.doc.meta.entries.extend([region, graph]);
        let door = [3, -60, 3];
        assert!(place_block(&mut editor, door, "minecraft:oak_door"));
        let form = Form {
            template: Template::Door,
            name: "Gate".into(),
            region: Some(region_id),
            story: None,
            creature: None,
            animation: None,
            door: [3, -59, 3],
            key: "minecraft:tripwire_hook".into(),
            prompt: "Find the key".into(),
            error: None,
        };
        form.apply(&mut editor, graph_id)?;
        let nodes = &editor.doc.meta.entry(graph_id).unwrap().logic.nodes;
        assert_eq!(nodes.len(), 5);
        assert!(nodes[2].args[1].contains("half=lower"));
        assert!(nodes[3].args[1].contains("half=upper"));
        assert!(nodes[2..4]
            .iter()
            .all(|node| node.args[1].contains("open=true")));
        assert_eq!(nodes[1].other, Some(nodes[4].id));
        let condition = nodes[1].id;
        store.save(&mut editor.doc, &Cover::Keep)?;
        let function = format!(
            "datapacks/voxel_atlas/data/voxel_atlas/functions/logic/{graph_id}/{}/false.mcfunction",
            condition.simple()
        );
        let normal = std::fs::read_to_string(store.world(editor.doc.meta.id).join(&function))?;
        assert!(!normal.contains("VA_TRACE"));
        let copy = temp.path().join("play-copy");
        project::write_logic_trace(&editor.doc.meta, &copy)?;
        let trace = std::fs::read_to_string(copy.join(function))?;
        assert!(trace.contains(&format!(
            "[VA_TRACE] {graph_id} {} false",
            condition.simple()
        )));
        assert!(trace.ends_with(&normal));
        Ok(())
    }
}
