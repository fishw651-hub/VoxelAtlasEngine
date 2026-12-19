use super::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const LIMIT: usize = 64;

#[derive(Serialize, Deserialize)]
struct Snapshot {
    meta: Vec<u8>,
    cover: Cover,
}

type BlockChange = (minecraft::BlockEditState, minecraft::BlockEditState);
type BlockChanges = BTreeMap<Pos, BlockChange>;

#[derive(Serialize, Deserialize)]
struct Edit {
    before: Snapshot,
    after: Snapshot,
    blocks: Vec<(Pos, BlockChange)>,
}

#[derive(Default, Serialize, Deserialize)]
struct SavedHistory {
    undo: Vec<Edit>,
    redo: Vec<Edit>,
}

#[derive(Default)]
pub(super) struct History {
    saved: SavedHistory,
    active: Option<(egui::ViewportId, Snapshot, BlockChanges)>,
    saved_cover: Option<Vec<u8>>,
    path: Option<PathBuf>,
    saved_this_frame: bool,
}

impl Editor {
    pub(super) fn init_history(&mut self, world: &Path) {
        self.history.saved_cover = std::fs::read(world.join("icon.png")).ok();
        let Some(parent) = world.parent() else {
            return;
        };
        let path = parent.join("edit-history.json.gz");
        if let Ok(file) = std::fs::File::open(&path) {
            let reader = flate2::read::GzDecoder::new(file);
            if let Ok((meta, history)) =
                serde_json::from_reader::<_, (serde_json::Value, SavedHistory)>(reader)
            {
                if serde_json::to_value(&self.doc.meta).is_ok_and(|current| current == meta) {
                    self.history.saved = history;
                }
            }
        }
        self.history.path = Some(path);
    }

    pub(super) fn history_saved(&mut self) -> Result<()> {
        match &self.pending_cover {
            Cover::Keep => {}
            Cover::Remove => self.history.saved_cover = None,
            Cover::Replace(bytes) => self.history.saved_cover = Some(bytes.clone()),
        }
        if self.history.active.is_some() {
            self.history.saved_this_frame = true;
            return Ok(());
        }
        self.persist_history()
    }

    pub(super) fn history_in_progress(&self) -> bool {
        self.history.active.is_some()
    }

    fn persist_history(&self) -> Result<()> {
        let Some(path) = &self.history.path else {
            return Ok(());
        };
        let mut output = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        serde_json::to_writer(&mut output, &(&self.doc.meta, &self.history.saved))?;
        minecraft::atomic_write(path, &output.finish()?)
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            meta: serde_json::to_vec(&self.doc.meta).expect("项目数据可序列化"),
            cover: match &self.pending_cover {
                Cover::Keep => self
                    .history
                    .saved_cover
                    .clone()
                    .map_or(Cover::Remove, Cover::Replace),
                cover => cover.clone(),
            },
        }
    }

    pub(super) fn begin_history(&mut self, ctx: &Context) -> bool {
        self.begin_history_for(ctx, true)
    }

    /// allow_new 为 false 时只延续本窗口已开始的编辑事务，不给纯视角操作生成快照。
    pub(super) fn begin_history_for(&mut self, ctx: &Context, allow_new: bool) -> bool {
        let mut redo_modifiers = egui::Modifiers::COMMAND;
        redo_modifiers.shift = true;
        if !ctx.wants_keyboard_input() {
            let change = ctx.input_mut(|input| {
                if input.consume_key(redo_modifiers, egui::Key::Z)
                    || input.consume_key(egui::Modifiers::COMMAND, egui::Key::Y)
                {
                    Some(true)
                } else if input.consume_key(egui::Modifiers::COMMAND, egui::Key::Z) {
                    Some(false)
                } else {
                    None
                }
            });
            if let Some(redo) = change {
                self.restore_history(redo);
            }
        }
        let viewport = ctx.viewport_id();
        let input = ctx.input(|input| {
            input.pointer.primary_down()
                || input.events.iter().any(|event| {
                    !matches!(
                        event,
                        egui::Event::PointerMoved(_)
                            | egui::Event::MouseMoved(_)
                            | egui::Event::PointerGone
                    )
                })
        });
        let active_here = self
            .history
            .active
            .as_ref()
            .is_some_and(|active| active.0 == viewport);
        if !allow_new && !active_here {
            if input
                && self
                    .history
                    .active
                    .as_ref()
                    .is_some_and(|active| active.0 != viewport)
            {
                self.commit_history();
            }
            return false;
        }
        if !input && !active_here {
            return false;
        }
        if self
            .history
            .active
            .as_ref()
            .is_some_and(|active| active.0 != viewport)
        {
            self.commit_history();
        }
        if self.history.active.is_none() {
            self.history.active = Some((viewport, self.snapshot(), BTreeMap::new()));
        }
        self.doc.world.record_edits();
        true
    }

    pub(super) fn end_history(&mut self, ctx: &Context, started: bool) {
        if !started {
            return;
        }
        let edits = self.doc.world.finish_edits();
        if let Some((_, _, blocks)) = &mut self.history.active {
            for (pos, before, after) in edits {
                match blocks.entry(pos) {
                    std::collections::btree_map::Entry::Occupied(mut entry) => {
                        entry.get_mut().1 = after
                    }
                    std::collections::btree_map::Entry::Vacant(entry) => {
                        entry.insert((before, after));
                    }
                }
            }
        }
        if !ctx.input(|input| input.pointer.primary_down()) {
            self.commit_history();
            if std::mem::take(&mut self.history.saved_this_frame) && !self.dirty() {
                if let Err(error) = self.persist_history() {
                    self.status = (format!("地图已保存，无法写入撤销记录：{error:#}"), true);
                }
            }
        }
    }

    fn commit_history(&mut self) {
        let Some((_, before, mut blocks)) = self.history.active.take() else {
            return;
        };
        let after = self.snapshot();
        blocks.retain(|_, (before, after)| before != after);
        if blocks.is_empty() && before.meta == after.meta && before.cover == after.cover {
            return;
        }
        self.history.saved.redo.clear();
        if self.history.saved.undo.len() == LIMIT {
            self.history.saved.undo.remove(0);
        }
        self.history.saved.undo.push(Edit {
            before,
            after,
            blocks: blocks.into_iter().collect(),
        });
    }

    pub(super) fn history_menu(&mut self, ui: &mut Ui) {
        if ui
            .add_enabled(
                !self.history.saved.undo.is_empty(),
                egui::Button::new("撤销  Ctrl+Z"),
            )
            .clicked()
        {
            self.restore_history(false);
            ui.close_menu();
        }
        if ui
            .add_enabled(
                !self.history.saved.redo.is_empty(),
                egui::Button::new("重做  Ctrl+Y"),
            )
            .clicked()
        {
            self.restore_history(true);
            ui.close_menu();
        }
    }

    fn restore_history(&mut self, redo: bool) {
        let viewport = self.history.active.as_ref().map(|active| active.0);
        self.commit_history();
        let source = if redo {
            &mut self.history.saved.redo
        } else {
            &mut self.history.saved.undo
        };
        if let Some(edit) = source.pop() {
            let snapshot = if redo { &edit.after } else { &edit.before };
            self.doc.meta = serde_json::from_slice(&snapshot.meta).expect("项目历史可读取");
            self.pending_cover.clone_from(&snapshot.cover);
            for (pos, (before, after)) in &edit.blocks {
                self.doc
                    .world
                    .apply_edit(*pos, if redo { after } else { before });
            }
            self.doc.dirty = true;
            self.block_identifier_draft = None;
            self.sign_draft = None;
            self.status = (if redo { "已重做" } else { "已撤销" }.into(), false);
            let destination = if redo {
                &mut self.history.saved.undo
            } else {
                &mut self.history.saved.redo
            };
            destination.push(edit);
        }
        if let Some(viewport) = viewport {
            self.history.active = Some((viewport, self.snapshot(), BTreeMap::new()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grouped_blocks_and_deleted_references_survive_save_and_reopen() -> Result<()> {
        use crate::project::LogicKind;
        let temp = tempfile::tempdir()?;
        let store = Store::new(temp.path().join("projects"))?;
        let meta = store.create(
            Details {
                name: "Undo".into(),
                ..Default::default()
            },
            &Cover::Keep,
        )?;
        let world_path = store.world(meta.id);
        let mut editor = Editor::new(store.open(meta)?);
        editor.init_history(&world_path);
        let region = Entry::new(Kind::Region, "Gate", "");
        let region_id = region.id;
        let mut script = Entry::new(Kind::Script, "Trigger", "");
        script.logic.add(LogicKind::Enter);
        script.logic.nodes[0].reference = Some(region_id);
        let graph = script.id;
        editor.doc.meta.entries.extend([region, script]);
        let before = editor.snapshot();
        editor.doc.world.record_edits();
        let a = [0, -60, 0];
        let b = [1, -60, 0];
        assert!(editor.doc.world.set(a, "minecraft:stone"));
        assert!(editor.doc.world.set(b, "minecraft:stone"));
        editor
            .doc
            .meta
            .entries
            .retain(|entry| entry.id != region_id);
        editor.doc.meta.forget(&[region_id]);
        let blocks = editor
            .doc
            .world
            .finish_edits()
            .into_iter()
            .map(|(p, before, after)| (p, (before, after)))
            .collect();
        editor.history.active = Some((egui::ViewportId::ROOT, before, blocks));
        editor.commit_history();
        editor.save(&store, &Atlas::fallback())?;

        let mut editor = Editor::new(store.open(store.list()?.remove(0))?);
        editor.init_history(&world_path);
        editor.restore_history(false);
        assert_eq!(
            editor.doc.meta.entry(graph).unwrap().logic.nodes[0].reference,
            Some(region_id)
        );
        assert!(editor.doc.meta.entry(region_id).is_some());
        assert!([a, b]
            .into_iter()
            .all(|position| editor.doc.world.block(position) == AIR));
        editor.restore_history(true);
        assert!(editor.doc.meta.entry(region_id).is_none());
        assert_eq!(
            editor.doc.meta.entry(graph).unwrap().logic.nodes[0].reference,
            None
        );
        assert!([a, b]
            .into_iter()
            .all(|position| editor.doc.world.block(position) == "minecraft:stone"));
        Ok(())
    }

    #[test]
    fn view_only_input_does_not_open_or_corrupt_a_history_transaction() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let store = Store::new(temp.path().join("projects"))?;
        let meta = store.create(
            Details {
                name: "仅视图".into(),
                ..Default::default()
            },
            &Cover::Keep,
        )?;
        let world_path = store.world(meta.id);
        let mut editor = Editor::new(store.open(meta)?);
        editor.init_history(&world_path);
        let press = || egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::pos2(0., 0.),
                egui::vec2(800., 600.),
            )),
            events: vec![egui::Event::PointerButton {
                pos: egui::pos2(240., 180.),
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::default(),
            }],
            ..Default::default()
        };

        let ctx = Context::default();
        let _ = ctx.run(press(), |ctx| {
            assert!(!editor.begin_history_for(ctx, false));
            editor.end_history(ctx, false);
        });
        assert!(!editor.history_in_progress());
        assert!(editor.history.saved.undo.is_empty());

        let _ = ctx.run(press(), |ctx| {
            assert!(editor.begin_history_for(ctx, true));
        });
        assert!(editor.history_in_progress());
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            assert!(editor.begin_history_for(ctx, false));
        });
        assert!(editor.history_in_progress());
        editor.commit_history();
        assert!(!editor.history_in_progress());
        assert!(editor.history.saved.undo.is_empty());
        Ok(())
    }
}
