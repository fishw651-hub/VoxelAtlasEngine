use super::*;
use std::{
    collections::VecDeque,
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::PathBuf,
};

#[derive(Default)]
pub(super) struct Trace {
    path: Option<PathBuf>,
    offset: u64,
    incomplete: Vec<u8>,
    records: VecDeque<Record>,
}

struct Record {
    graph: Uuid,
    node: Uuid,
    event: &'static str,
    executor: String,
}

impl Trace {
    pub(super) fn attach(&mut self, path: PathBuf) {
        *self = Self {
            path: Some(path),
            ..Self::default()
        };
    }

    fn poll(&mut self) -> std::io::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let mut file = File::open(path)?;
        let size = file.metadata()?.len();
        let start = if size < self.offset {
            0
        } else {
            self.offset.max(size.saturating_sub(131_072))
        };
        if start != self.offset {
            self.incomplete.clear();
        }
        file.seek(SeekFrom::Start(start))?;
        self.offset = start + file.take(size - start).read_to_end(&mut self.incomplete)? as u64;
        let Some(last_line) = self.incomplete.iter().rposition(|byte| *byte == b'\n') else {
            return Ok(());
        };
        for line in self.incomplete[..last_line].split(|byte| *byte == b'\n') {
            if let Some(record) = Record::parse(&String::from_utf8_lossy(line)) {
                self.records.push_back(record);
                if self.records.len() > 400 {
                    self.records.pop_front();
                }
            }
        }
        self.incomplete.drain(..=last_line);
        Ok(())
    }

    pub(super) fn viewer(
        &mut self,
        ui: &mut Ui,
        graph_id: Uuid,
        graph: &project::LogicGraph,
    ) -> Option<Uuid> {
        if self.path.is_none() {
            ui.label("从项目窗口的「游戏 → 启动试玩并记录逻辑」开始调试。");
            return None;
        }
        let _ = self.poll();
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(600));
        let mut focus = None;
        ui.horizontal(|ui| {
            ui.strong("试玩运行记录");
            if ui.small_button("清空").clicked() {
                self.records.retain(|record| record.graph != graph_id);
            }
        });
        let mut records = self
            .records
            .iter()
            .rev()
            .filter(|record| record.graph == graph_id)
            .peekable();
        if records.peek().is_none() {
            ui.label("正在等待此逻辑图的首次触发。");
        }
        egui::ScrollArea::vertical()
            .id_salt("logic trace")
            .max_height(106.)
            .show(ui, |ui| {
                for record in records {
                    let Some(node) = graph.nodes.iter().find(|node| node.id == record.node) else {
                        continue;
                    };
                    let executor = if record.executor.is_empty() {
                        "无实体执行者"
                    } else {
                        &record.executor
                    };
                    if ui
                        .selectable_label(
                            false,
                            format!("{} · {} · {executor}", node.kind.label(), record.event),
                        )
                        .clicked()
                    {
                        focus = Some(node.id);
                    }
                }
            });
        focus
    }
}

impl Record {
    fn parse(line: &str) -> Option<Self> {
        let (_, payload) = line.split_once("[CHAT] [VA_TRACE] ")?;
        let mut parts = payload.splitn(4, ' ');
        let graph = parts.next()?.parse().ok()?;
        let node = parts.next()?.parse().ok()?;
        let event = match parts.next()?.trim_end() {
            "input" => "收到触发",
            "run" => "开始执行",
            "true" => "条件成立",
            "false" => "条件不成立",
            "loop" => "执行循环体",
            "done" => "离开循环",
            "missing" => "未绑定资源，已跳过",
            _ => return None,
        };
        let executor = parts.next().unwrap_or_default().trim().to_owned();
        Some(Self {
            graph,
            node,
            event,
            executor,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_a_partial_log_record_without_replaying_old_lines() -> Result<()> {
        use std::io::Write;
        let mut log = tempfile::NamedTempFile::new()?;
        let graph_id = Uuid::new_v4();
        let node_id = Uuid::new_v4();
        let mut trace = Trace::default();
        trace.attach(log.path().to_path_buf());
        write!(
            log,
            "[12:00:00] [Render thread/INFO]: [CHAT] [VA_TRACE] {graph_id} {} false Al",
            node_id.simple()
        )?;
        log.flush()?;
        trace.poll()?;
        assert!(trace.records.is_empty());
        writeln!(log, "ex")?;
        log.flush()?;
        trace.poll()?;
        trace.poll()?;
        assert_eq!(trace.records.len(), 1);
        let record = &trace.records[0];
        assert_eq!((record.graph, record.node), (graph_id, node_id));
        assert_eq!(
            (record.event, record.executor.as_str()),
            ("条件不成立", "Alex")
        );
        Ok(())
    }
}
