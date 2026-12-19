use super::*;

#[derive(Clone, Copy)]
pub(super) enum Location {
    Map,
    Story(Option<Uuid>),
    Logic(Uuid, Option<Uuid>),
    Animation(animation::Target),
    Entry(Uuid),
}

#[derive(Default)]
pub(super) struct Navigation {
    back: Vec<ReturnTo>,
    pub(super) logic_focus: Option<(Uuid, Uuid)>,
}

struct ReturnTo {
    location: Location,
    story: Option<StoryState>,
    map: Option<MapView>,
}

struct MapView {
    camera: Camera,
    selection: Option<Uuid>,
    binding: Option<Pos>,
    block: Option<Pos>,
    decoration: Option<Uuid>,
}

impl Editor {
    pub(super) fn jump(&mut self, ctx: &Context, from: Location, to: Location) {
        if self.navigation.back.len() == 32 {
            self.navigation.back.remove(0);
        }
        self.navigation.back.push(ReturnTo {
            location: from,
            story: matches!(from, Location::Story(_)).then(|| self.story.clone()),
            map: matches!(from, Location::Map | Location::Entry(_)).then(|| MapView {
                camera: self.camera.clone(),
                selection: self.selection,
                binding: self.binding_selection,
                block: self.block_selection,
                decoration: self.decoration_selection,
            }),
        });
        self.navigate(ctx, to);
    }

    pub(super) fn back_button(&mut self, ui: &mut Ui) -> bool {
        if self.navigation.back.is_empty() || !ui.small_button("← 返回上一处").clicked() {
            return false;
        }
        if let Some(previous) = self.navigation.back.pop() {
            self.navigate(ui.ctx(), previous.location);
            if let Some(story) = previous.story {
                self.story = story;
            }
            if let Some(map) = previous.map {
                if self.camera.origin.x != map.camera.origin.x
                    || self.camera.origin.z != map.camera.origin.z
                {
                    if let Err(error) = self
                        .doc
                        .world
                        .load_area(map.camera.origin.x, map.camera.origin.z)
                    {
                        self.status = (format!("无法恢复地图视图：{error:#}"), true);
                    }
                }
                self.camera = map.camera;
                self.selection = map.selection;
                self.binding_selection = map.binding;
                self.block_selection = map.block;
                self.decoration_selection = map.decoration;
                self.geometry = None;
            }
        }
        true
    }

    fn navigate(&mut self, ctx: &Context, to: Location) {
        self.dialog = None;
        self.logic_window = None;
        self.open_animation = None;
        let project_id = self.doc.meta.id;
        let viewport = match to {
            Location::Map => viewport_of(project_id),
            Location::Entry(id) => {
                if self.doc.meta.entry(id).is_some() {
                    self.selection = Some(id);
                    self.block_selection = None;
                    self.binding_selection = None;
                    self.decoration_selection = None;
                }
                viewport_of(project_id)
            }
            Location::Story(node) => {
                if let Some(node) = node {
                    self.story.focus_node(node);
                }
                self.dialog = Some(ProjectDialog::Story);
                viewport_of(project_id)
            }
            Location::Logic(graph, node) => {
                self.logic_window = Some(graph);
                self.navigation.logic_focus = node.map(|node| (graph, node));
                egui::ViewportId::from_hash_of((project_id, "logic"))
            }
            Location::Animation(target) => {
                self.open_animation = Some(target);
                egui::ViewportId::from_hash_of((project_id, "animations"))
            }
        };
        ctx.send_viewport_cmd_to(viewport, egui::ViewportCommand::Focus);
    }
}

pub(super) fn resource(meta: &Meta, kind: project::LogicKind, id: Uuid) -> Option<Location> {
    match kind {
        project::LogicKind::Story => meta
            .stories
            .iter()
            .any(|node| node.id == id)
            .then_some(Location::Story(Some(id))),
        project::LogicKind::Preset => preset(meta, id),
        _ => meta.entry(id).map(|entry| match entry.kind {
            Kind::Animation => Location::Animation(animation::Target::File(id)),
            Kind::Script => Location::Logic(id, None),
            _ => Location::Entry(id),
        }),
    }
}

pub(super) fn preset(meta: &Meta, id: Uuid) -> Option<Location> {
    meta.animation_presets().find_map(|(entry, preset)| {
        (preset.id == id).then_some(Location::Animation(animation::Target::Preset(entry.id, id)))
    })
}

pub(super) fn references(ui: &mut Ui, meta: &Meta, id: Uuid) -> Option<Location> {
    let mut target = None;
    ui.menu_button("查找引用", |ui| {
        let mut found = false;
        for entry in &meta.entries {
            for node in entry
                .logic
                .nodes
                .iter()
                .filter(|node| node.reference == Some(id))
            {
                found = true;
                if ui
                    .button(format!(
                        "{} › {}",
                        project::plain(&entry.name),
                        node.kind.label()
                    ))
                    .clicked()
                {
                    target = Some(Location::Logic(entry.id, Some(node.id)));
                }
            }
        }
        for story in &meta.stories {
            if story.actor == Some(id) || uses_preset(&story.fields, id) {
                found = true;
                if ui
                    .button(format!("剧情 › {}", project::plain(&story.name)))
                    .clicked()
                {
                    target = Some(Location::Story(Some(story.id)));
                }
            }
        }
        if !found {
            ui.label("没有引用");
        }
        if target.is_some() {
            ui.close_menu();
        }
    });
    target
}

fn uses_preset(fields: &[project::StoryField], id: Uuid) -> bool {
    fields.iter().any(|field| {
        field.actions.iter().any(|action| action.preset == Some(id))
            || uses_preset(&field.children, id)
    })
}
