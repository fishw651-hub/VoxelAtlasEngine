use super::{AnimationConfig, CreatureKind, Entry, Keyframe, Kind, Meta};
use anyhow::{bail, ensure, Context, Result};
use glam::{EulerRot, Quat, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use uuid::Uuid;

pub const ANIMATION_PRESET_LIMIT: usize = 20;
pub const ANIMATION_SCENE_VERSION: u32 = 3;
pub const STAGE_MIN_SIZE: f32 = 2.;
pub const STAGE_MAX_SIZE: f32 = 256.;

/// The finite local area used by an animation file. Coordinates are stage
/// local: X runs left/right, Y goes up from the floor, Z runs forward/back.
/// When played in game, the function execution position is the floor centre.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AnimationStage {
    /// Legacy free dimensions, retained for migrating scene version 2.
    pub width: f32,
    pub depth: f32,
    pub height: f32,
    #[serde(default)]
    pub chunks: Option<StageChunks>,
    /// World Y corresponding to stage-local Y = 0.
    #[serde(default)]
    pub floor_y: Option<i32>,
}

impl Default for AnimationStage {
    fn default() -> Self {
        Self {
            width: 24.,
            depth: 24.,
            height: 12.,
            chunks: None,
            floor_y: Some(0),
        }
    }
}

impl AnimationStage {
    pub fn stage_width(self) -> f32 {
        self.chunks.map_or(self.width, |chunks| {
            (chunks.max[0].saturating_sub(chunks.min[0]) + 1) as f32 * 16.
        })
    }

    pub fn stage_depth(self) -> f32 {
        self.chunks.map_or(self.depth, |chunks| {
            (chunks.max[1].saturating_sub(chunks.min[1]) + 1) as f32 * 16.
        })
    }

    /// Absolute world position of local (0, 0, 0).
    pub fn anchor(self) -> [f64; 3] {
        let floor = self.floor_y.unwrap_or(0) as f64;
        match self.chunks {
            Some(chunks) => [
                (chunks.min[0] as f64 * 16. + (chunks.max[0] + 1) as f64 * 16.) * 0.5,
                floor,
                (chunks.min[1] as f64 * 16. + (chunks.max[1] + 1) as f64 * 16.) * 0.5,
            ],
            None => [0., floor, 0.],
        }
    }

    pub fn half_x(self) -> f32 {
        self.stage_width() * 0.5
    }

    pub fn half_z(self) -> f32 {
        self.stage_depth() * 0.5
    }

    pub fn contains(self, point: Vec3) -> bool {
        point.is_finite()
            && self.chunks.is_none_or(|_| {
                point.x >= -self.half_x()
                    && point.x <= self.half_x()
                    && point.z >= -self.half_z()
                    && point.z <= self.half_z()
            })
            && point.y >= 0.
            && point.y <= self.height
    }

    pub fn validate(self) -> Result<()> {
        ensure!(
            self.height.is_finite()
                && (STAGE_MIN_SIZE..=STAGE_MAX_SIZE).contains(&self.height)
                && self.chunks.is_none_or(|_| {
                    self.stage_width().is_finite()
                        && self.stage_depth().is_finite()
                        && (STAGE_MIN_SIZE..=STAGE_MAX_SIZE).contains(&self.stage_width())
                        && (STAGE_MIN_SIZE..=STAGE_MAX_SIZE).contains(&self.stage_depth())
                }),
            "舞台尺寸必须在 {STAGE_MIN_SIZE} 到 {STAGE_MAX_SIZE} 格之间"
        );
        if let Some(floor) = self.floor_y {
            ensure!(
                (-64..=320).contains(&floor) && floor as f32 + self.height <= 384.,
                "舞台地面高度或演出高度超出世界高度范围"
            );
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct StageChunks {
    pub min: [i32; 2],
    pub max: [i32; 2],
}

/// Optional scene-level behaviour for a root actor. Children, model bones and
/// animation presets do not carry this record.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SceneActor {
    pub scale: f32,
    pub initial_visible: bool,
    pub locked: bool,
    /// Initial horizontal facing, in degrees, composed with keyed yaw while no
    /// route is overriding the actor's heading.
    pub base_yaw: f32,
}

impl Default for SceneActor {
    fn default() -> Self {
        Self {
            scale: 1.,
            initial_visible: true,
            locked: false,
            base_yaw: 0.,
        }
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct StoryAnimation {
    pub preset: Option<Uuid>,
    pub wait: bool,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct AnimationPreset {
    pub id: Uuid,
    pub name: String,
    pub animation: AnimationConfig,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AnimationTimeline {
    pub tracks: Vec<AnimationTrack>,
    pub easing: AnimationEasing,
    pub hold: bool,
    #[serde(default)]
    pub looped: bool,
    #[serde(default, skip_serializing)]
    pub audience: AnimationAudience,
    #[serde(default, skip_serializing)]
    pub camera: bool,
    #[serde(default)]
    pub routes: Vec<AnimationRoute>,
    #[serde(default)]
    pub motions: Vec<AnimationMotion>,
    #[serde(default)]
    pub cues: Vec<AnimationCue>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum AnimationAudience {
    #[default]
    Trigger,
    Everyone,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum AnimationEasing {
    #[default]
    Linear,
    Smooth,
    Step,
}

impl AnimationEasing {
    pub fn label(self) -> &'static str {
        match self {
            Self::Linear => "线性",
            Self::Smooth => "缓入缓出",
            Self::Step => "逐帧切换",
        }
    }

    pub fn evaluate(self, t: f32) -> f32 {
        let t = t.clamp(0., 1.);
        match self {
            Self::Linear => t,
            Self::Smooth => t * t * (3. - 2. * t),
            Self::Step => 0.,
        }
    }
}

/// A path is geometry, not a duration. An [`AnimationMotion`] puts a path on
/// the timeline for one root actor. All points are in stage space, in blocks.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AnimationRoute {
    pub id: Uuid,
    pub name: String,
    pub points: Vec<[f32; 3]>,
    pub closed: bool,
    /// When enabled, a Catmull-Rom curve passes through the same waypoints.
    pub smooth: bool,
}

impl Default for AnimationRoute {
    fn default() -> Self {
        Self {
            id: Uuid::new_v4(),
            name: "路线".into(),
            points: vec![[0., 0., 0.], [0., 0., 2.]],
            closed: false,
            smooth: true,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnimationRouteMode {
    #[default]
    Once,
    Loop,
    PingPong,
}

impl AnimationRouteMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Once => "走一次",
            Self::Loop => "绕圈循环",
            Self::PingPong => "往返",
        }
    }
}

/// A route-driven root-motion span. During the span it replaces the keyed
/// translation (and yaw when `orient` is set) instead of adding another delta.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AnimationMotion {
    pub id: Uuid,
    pub track: Uuid,
    pub route: Uuid,
    pub start: u32,
    pub duration: u32,
    pub mode: AnimationRouteMode,
    pub easing: AnimationEasing,
    pub orient: bool,
    pub heading: f32,
}

impl Default for AnimationMotion {
    fn default() -> Self {
        Self {
            id: Uuid::new_v4(),
            track: Uuid::nil(),
            route: Uuid::nil(),
            start: 0,
            duration: 20,
            mode: AnimationRouteMode::Once,
            easing: AnimationEasing::Linear,
            orient: true,
            heading: 0.,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SoundSource {
    #[default]
    Master,
    Music,
    Record,
    Weather,
    Block,
    Hostile,
    Neutral,
    Player,
    Ambient,
    Voice,
}

impl SoundSource {
    pub const ALL: [Self; 10] = [
        Self::Master,
        Self::Music,
        Self::Record,
        Self::Weather,
        Self::Block,
        Self::Hostile,
        Self::Neutral,
        Self::Player,
        Self::Ambient,
        Self::Voice,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Master => "master",
            Self::Music => "music",
            Self::Record => "record",
            Self::Weather => "weather",
            Self::Block => "block",
            Self::Hostile => "hostile",
            Self::Neutral => "neutral",
            Self::Player => "player",
            Self::Ambient => "ambient",
            Self::Voice => "voice",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Master => "主音量",
            Self::Music => "音乐",
            Self::Record => "唱片机",
            Self::Weather => "天气",
            Self::Block => "方块",
            Self::Hostile => "敌对生物",
            Self::Neutral => "中立生物",
            Self::Player => "玩家",
            Self::Ambient => "环境",
            Self::Voice => "语音",
        }
    }
}

/// Typed actions are deliberately closed. There is no command-string variant:
/// gameplay can listen to `Broadcast` through the existing logic graph, but
/// animation data itself never becomes executable text.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AnimationOperation {
    Visible {
        visible: bool,
    },
    Sound {
        sound: String,
        #[serde(default)]
        source: SoundSource,
        #[serde(default = "default_sound_volume")]
        volume: f32,
        #[serde(default = "default_sound_pitch")]
        pitch: f32,
    },
    Broadcast {
        channel: String,
    },
}

fn default_sound_volume() -> f32 {
    1.
}

fn default_sound_pitch() -> f32 {
    1.
}

impl AnimationOperation {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Visible { visible: true } => "显示对象",
            Self::Visible { visible: false } => "隐藏对象",
            Self::Sound { .. } => "播放声音",
            Self::Broadcast { .. } => "发送广播",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AnimationCue {
    pub id: Uuid,
    pub tick: u32,
    /// `None` means the stage origin; otherwise the action is anchored to one
    /// of the animation's tracks.
    pub target: Option<Uuid>,
    pub action: AnimationOperation,
}

impl Default for AnimationCue {
    fn default() -> Self {
        Self {
            id: Uuid::new_v4(),
            tick: 0,
            target: None,
            action: AnimationOperation::Broadcast {
                channel: "animation".into(),
            },
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct AnimationTrack {
    pub id: Uuid,
    pub name: String,
    pub parent: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_part: Option<Uuid>,
    pub subject: AnimationSubject,
    pub offset: [f32; 3],
    pub hold: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scene: Option<SceneActor>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AnimationSubject {
    Project(Uuid),
    HumanoidRig(Uuid),
    HumanoidPart(Uuid, HumanoidPart),
    Block(String),
    Item(String),
    /// Kept only so old project files can be read and then cleaned up. No
    /// editor or generator accepts this subject after migration.
    Camera,
}

impl AnimationSubject {
    pub fn entry_id(&self) -> Option<Uuid> {
        match *self {
            Self::Project(id) | Self::HumanoidRig(id) | Self::HumanoidPart(id, _) => Some(id),
            _ => None,
        }
    }

    pub fn remap_entry(&mut self, from: Uuid, to: Uuid) {
        match self {
            Self::Project(id) | Self::HumanoidRig(id) | Self::HumanoidPart(id, _)
                if *id == from =>
            {
                *id = to
            }
            _ => {}
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum HumanoidPart {
    Body,
    Head,
    RightArm,
    LeftArm,
    RightLeg,
    LeftLeg,
}

impl HumanoidPart {
    pub const ALL: [Self; 6] = [
        Self::Body,
        Self::Head,
        Self::RightArm,
        Self::LeftArm,
        Self::RightLeg,
        Self::LeftLeg,
    ];

    pub(crate) fn asset(self) -> &'static str {
        match self {
            Self::Body => "body",
            Self::Head => "head",
            Self::RightArm => "right_arm",
            Self::LeftArm => "left_arm",
            Self::RightLeg => "right_leg",
            Self::LeftLeg => "left_leg",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Body => "身体",
            Self::Head => "头部",
            Self::RightArm => "右臂",
            Self::LeftArm => "左臂",
            Self::RightLeg => "右腿",
            Self::LeftLeg => "左腿",
        }
    }

    pub(crate) fn pivot(self) -> Vec3 {
        match self {
            Self::Body => Vec3::new(0., 12., 0.),
            Self::Head => Vec3::new(0., 24., 0.),
            Self::RightArm => Vec3::new(-6., 22., 0.),
            Self::LeftArm => Vec3::new(6., 22., 0.),
            Self::RightLeg => Vec3::new(-2., 12., 0.),
            Self::LeftLeg => Vec3::new(2., 12., 0.),
        }
    }
}

impl AnimationTrack {
    pub fn new(name: impl Into<String>, subject: AnimationSubject, parent: Option<Uuid>) -> Self {
        Self {
            id: Uuid::new_v4(),
            name: name.into(),
            subject,
            parent,
            model_part: None,
            offset: [0.; 3],
            hold: false,
            scene: None,
        }
    }
}

impl AnimationConfig {
    pub(super) fn remove_entries(&mut self, removed: &[Uuid]) {
        let Some(timeline) = &mut self.timeline else {
            return;
        };
        let tracks: HashSet<_> = timeline
            .tracks
            .iter()
            .filter(|track| {
                track
                    .subject
                    .entry_id()
                    .is_some_and(|id| removed.contains(&id))
            })
            .map(|track| track.id)
            .collect();
        timeline.tracks.retain(|track| !tracks.contains(&track.id));
        for track in &mut timeline.tracks {
            if track.parent.is_some_and(|id| tracks.contains(&id)) {
                track.parent = None;
            }
        }
        self.keyframes
            .retain(|frame| frame.actor.is_none_or(|id| !tracks.contains(&id)));
        timeline
            .motions
            .retain(|motion| !tracks.contains(&motion.track));
        for cue in &mut timeline.cues {
            if cue.target.is_some_and(|id| tracks.contains(&id)) {
                cue.target = None;
            }
        }
    }

    /// Upgrade old timelines in place. Returns true when anything had to be
    /// removed or converted. Camera tracks and untyped command strings are not
    /// representable in the active result; the store keeps a backup first.
    pub fn upgrade(&mut self, entries: &[Entry]) -> bool {
        let mut changed = false;
        if self.timeline.is_none() {
            let tracks = self
                .actors
                .iter()
                .map(|id| AnimationTrack {
                    id: *id,
                    name: entries
                        .iter()
                        .find(|entry| entry.id == *id)
                        .map_or("生物", |entry| entry.name.as_str())
                        .to_owned(),
                    parent: None,
                    model_part: None,
                    subject: AnimationSubject::Project(*id),
                    offset: [0.; 3],
                    hold: false,
                    scene: None,
                })
                .collect();
            self.timeline = Some(AnimationTimeline {
                tracks,
                ..Default::default()
            });
            self.actors.clear();
            changed = true;
        }
        let timeline = self.timeline.as_mut().unwrap();
        let removed: HashSet<Uuid> = timeline
            .tracks
            .iter()
            .filter(|track| track.subject == AnimationSubject::Camera)
            .map(|track| track.id)
            .collect();
        if !removed.is_empty() {
            timeline.tracks.retain(|track| !removed.contains(&track.id));
            for track in &mut timeline.tracks {
                if track.parent.is_some_and(|id| removed.contains(&id)) {
                    track.parent = None;
                }
            }
            self.keyframes
                .retain(|frame| frame.actor.is_none_or(|id| !removed.contains(&id)));
            changed = true;
        }
        if timeline.camera || timeline.audience != AnimationAudience::Trigger {
            timeline.camera = false;
            timeline.audience = AnimationAudience::Trigger;
            changed = true;
        }
        // Old sound fields lived on pose keys. Move them to one explicit cue
        // each, then erase both retired text fields from the active document.
        for frame in &mut self.keyframes {
            if !frame.sound.trim().is_empty() {
                let sound = std::mem::take(&mut frame.sound);
                timeline.cues.push(AnimationCue {
                    id: Uuid::new_v4(),
                    tick: frame.tick,
                    target: frame.actor,
                    action: AnimationOperation::Sound {
                        sound,
                        source: SoundSource::Master,
                        volume: 1.,
                        pitch: 1.,
                    },
                });
                changed = true;
            }
            if !frame.command.is_empty() {
                frame.command.clear();
                changed = true;
            }
            if frame.roll == 0. {
                // Keep old poses byte-for-byte stable when already rolled.
            }
        }
        if self.scene_version < 2 {
            self.migrate_scene();
            changed = true;
        }
        if self.scene_version < ANIMATION_SCENE_VERSION {
            if self.stage.chunks.is_none() {
                let nx = ((self.stage.stage_width() / 16.).ceil() as i32).max(1);
                let nz = ((self.stage.stage_depth() / 16.).ceil() as i32).max(1);
                self.stage.chunks = Some(StageChunks {
                    min: [-(nx / 2), -(nz / 2)],
                    max: [nx - 1 - nx / 2, nz - 1 - nz / 2],
                });
            }
            if self.stage.floor_y.is_none() {
                self.stage.floor_y = Some(0);
            }
            self.stage.width = self.stage.stage_width();
            self.stage.depth = self.stage.stage_depth();
            self.scene_version = ANIMATION_SCENE_VERSION;
            changed = true;
        }
        changed
    }

    /// Replace a whole-model track while retaining its keyframes and any existing children.
    pub fn add_humanoid_joints(&mut self, track_id: Uuid, entry: &Entry) -> bool {
        if entry.kind != Kind::Creature || entry.creature.kind != CreatureKind::Humanoid {
            return false;
        }
        let Some(timeline) = &mut self.timeline else {
            return false;
        };
        let Some(root) = timeline.tracks.iter_mut().find(|track| {
            track.id == track_id && track.subject == AnimationSubject::Project(entry.id)
        }) else {
            return false;
        };
        root.subject = AnimationSubject::HumanoidRig(entry.id);
        seed_pose(&mut self.keyframes, track_id);
        let mut body = track_id;
        for part in HumanoidPart::ALL {
            let is_body = part == HumanoidPart::Body;
            let parent = if is_body { track_id } else { body };
            let pivot = if is_body {
                Vec3::ZERO
            } else {
                HumanoidPart::Body.pivot()
            };
            let mut joint = AnimationTrack::new(
                part.label(),
                AnimationSubject::HumanoidPart(entry.id, part),
                Some(parent),
            );
            joint.offset = ((part.pivot() - pivot) / 16.).to_array();
            if is_body {
                body = joint.id;
            }
            seed_pose(&mut self.keyframes, joint.id);
            timeline.tracks.push(joint);
        }
        true
    }

    pub fn add_object(&mut self, track: AnimationTrack, entries: &[Entry]) {
        let id = track.id;
        let entry = track
            .subject
            .entry_id()
            .and_then(|id| entries.iter().find(|entry| entry.id == id));
        self.timeline
            .get_or_insert_with(AnimationTimeline::default)
            .tracks
            .push(track);
        if let Some(entry) = entry {
            self.add_humanoid_joints(id, entry);
        }
    }

    /// Top-level performance objects. Model bones, humanoid joints and props
    /// parented to another object are implementation channels, not actors.
    pub fn actor_roots(&self) -> Vec<&AnimationTrack> {
        self.timeline.as_ref().map_or_else(Vec::new, |timeline| {
            timeline
                .tracks
                .iter()
                .filter(|track| {
                    track.parent.is_none()
                        && !matches!(track.subject, AnimationSubject::HumanoidPart(..))
                        && track.subject != AnimationSubject::Camera
                })
                .collect()
        })
    }

    pub fn actor_root(&self, track: Uuid) -> Option<Uuid> {
        let timeline = self.timeline.as_ref()?;
        let mut current = timeline
            .tracks
            .iter()
            .find(|candidate| candidate.id == track)?;
        let mut guard = 0;
        while let Some(parent) = current.parent {
            guard += 1;
            if guard > timeline.tracks.len() {
                return None;
            }
            current = timeline
                .tracks
                .iter()
                .find(|candidate| candidate.id == parent)?;
        }
        Some(current.id)
    }

    pub fn actor_descendants(&self, actor: Uuid) -> Vec<Uuid> {
        let Some(timeline) = self.timeline.as_ref() else {
            return Vec::new();
        };
        let mut result = vec![actor];
        let mut cursor = 0;
        while cursor < result.len() {
            let parent = result[cursor];
            for track in &timeline.tracks {
                if track.parent == Some(parent) && !result.contains(&track.id) {
                    result.push(track.id);
                }
            }
            cursor += 1;
        }
        result
    }

    pub fn add_scene_actor(&mut self, mut track: AnimationTrack, entries: &[Entry]) -> Uuid {
        let id = track.id;
        track.scene = Some(track.scene.clone().unwrap_or_default());
        self.add_object(track, entries);
        id
    }

    pub fn ensure_actor_scene(&mut self, actor: Uuid) -> Option<&mut SceneActor> {
        let track = self
            .timeline
            .as_mut()?
            .tracks
            .iter_mut()
            .find(|track| track.id == actor && track.parent.is_none())?;
        track.scene.get_or_insert_with(SceneActor::default);
        track.scene.as_mut()
    }

    pub fn unique_actor_name(&self, base: &str) -> String {
        let names: HashSet<&str> = self
            .timeline
            .as_ref()
            .map_or_else(HashSet::new, |timeline| {
                timeline
                    .tracks
                    .iter()
                    .filter(|track| track.parent.is_none())
                    .map(|track| track.name.as_str())
                    .collect()
            });
        if !names.contains(base) {
            return base.to_owned();
        }
        for index in 2..10_000 {
            let candidate = format!("{base} {index}");
            if !names.contains(candidate.as_str()) {
                return candidate;
            }
        }
        format!("{base} 副本")
    }

    /// Clone an actor's complete performance: root, model/joint children,
    /// keyframes, cues aimed at it, and independent copies of the routes it
    /// uses. The source asset/model is shared by reference, never copied.
    pub fn duplicate_actor(&mut self, actor: Uuid) -> Option<Uuid> {
        let timeline = self.timeline.as_ref()?;
        let root = timeline
            .tracks
            .iter()
            .find(|track| track.id == actor && track.parent.is_none())?;
        let old_ids = self.actor_descendants(actor);
        let old_set: HashSet<Uuid> = old_ids.iter().copied().collect();
        let new_root = Uuid::new_v4();
        let mut id_map = HashMap::new();
        id_map.insert(actor, new_root);
        for old in old_ids.iter().skip(1) {
            id_map.insert(*old, Uuid::new_v4());
        }

        let used_route_ids: HashSet<Uuid> = timeline
            .motions
            .iter()
            .filter(|motion| old_set.contains(&motion.track))
            .map(|motion| motion.route)
            .collect();
        let mut route_map = HashMap::new();
        let mut routes = Vec::new();
        for route in timeline
            .routes
            .iter()
            .filter(|route| used_route_ids.contains(&route.id))
        {
            let mut copy = route.clone();
            copy.id = Uuid::new_v4();
            copy.name = format!("{} 副本", route.name);
            route_map.insert(route.id, copy.id);
            routes.push(copy);
        }
        let mut new_tracks = Vec::new();
        for old in timeline
            .tracks
            .iter()
            .filter(|track| old_set.contains(&track.id))
        {
            let mut copy = old.clone();
            copy.id = id_map[&old.id];
            copy.parent = old.parent.and_then(|parent| id_map.get(&parent).copied());
            if old.id == actor {
                copy.name = format!("{} 副本", root.name);
                copy.scene = Some(old.scene.clone().unwrap_or_default());
            }
            new_tracks.push(copy);
        }
        let mut frames: Vec<Keyframe> = self
            .keyframes
            .iter()
            .filter(|frame| frame.actor.is_some_and(|id| old_set.contains(&id)))
            .cloned()
            .collect();
        for frame in &mut frames {
            frame.actor = frame.actor.and_then(|id| id_map.get(&id).copied());
        }
        let motions: Vec<AnimationMotion> = timeline
            .motions
            .iter()
            .filter(|motion| old_set.contains(&motion.track))
            .filter_map(|motion| {
                let mapped_route = *route_map.get(&motion.route)?;
                let mut motion = motion.clone();
                motion.id = Uuid::new_v4();
                motion.track = id_map[&motion.track];
                motion.route = mapped_route;
                Some(motion)
            })
            .collect();
        let cues: Vec<AnimationCue> = timeline
            .cues
            .iter()
            .filter(|cue| cue.target.is_some_and(|target| old_set.contains(&target)))
            .cloned()
            .map(|mut cue| {
                cue.id = Uuid::new_v4();
                cue.target = cue.target.and_then(|id| id_map.get(&id).copied());
                cue
            })
            .collect();
        let timeline = self.timeline.as_mut()?;
        timeline.routes.extend(routes);
        timeline.tracks.extend(new_tracks);
        timeline.motions.extend(motions);
        timeline.cues.extend(cues);
        self.keyframes.extend(frames);
        Some(new_root)
    }

    pub fn remove_actor(&mut self, actor: Uuid) -> bool {
        let Some(timeline) = self.timeline.as_mut() else {
            return false;
        };
        if !timeline
            .tracks
            .iter()
            .any(|track| track.id == actor && track.parent.is_none())
        {
            return false;
        }
        let mut removed = HashSet::from([actor]);
        let mut cursor = Vec::from([actor]);
        while let Some(parent) = cursor.pop() {
            for track in &timeline.tracks {
                if track.parent == Some(parent) && removed.insert(track.id) {
                    cursor.push(track.id);
                }
            }
        }
        timeline.tracks.retain(|track| !removed.contains(&track.id));
        self.keyframes
            .retain(|frame| frame.actor.is_none_or(|id| !removed.contains(&id)));
        timeline
            .motions
            .retain(|motion| !removed.contains(&motion.track));
        timeline
            .cues
            .retain(|cue| cue.target.is_none_or(|id| !removed.contains(&id)));
        let used: HashSet<Uuid> = timeline.motions.iter().map(|motion| motion.route).collect();
        timeline.routes.retain(|route| used.contains(&route.id));
        true
    }

    /// Upgrade documents produced before the scene representation. Routes used
    /// to mean "actor.offset + point"; each used route is converted to absolute
    /// stage coordinates (and duplicated when two actors used different
    /// offsets), then the area is fitted around the existing performance.
    fn migrate_scene(&mut self) {
        let Some(timeline) = self.timeline.as_mut() else {
            self.scene_version = ANIMATION_SCENE_VERSION;
            return;
        };
        for track in &mut timeline.tracks {
            if track.parent.is_none()
                && !matches!(track.subject, AnimationSubject::HumanoidPart(..))
                && track.subject != AnimationSubject::Camera
            {
                track.scene.get_or_insert_with(SceneActor::default);
            }
        }
        let old_routes: HashMap<Uuid, AnimationRoute> = timeline
            .routes
            .iter()
            .cloned()
            .map(|route| (route.id, route))
            .collect();
        let referenced: HashSet<Uuid> =
            timeline.motions.iter().map(|motion| motion.route).collect();
        let tracks: HashMap<Uuid, [f32; 3]> = timeline
            .tracks
            .iter()
            .map(|track| (track.id, track.offset))
            .collect();
        let mut cache = HashMap::<(Uuid, [u32; 3]), AnimationRoute>::new();
        for motion in &mut timeline.motions {
            let Some(old) = old_routes.get(&motion.route) else {
                continue;
            };
            let offset = tracks.get(&motion.track).copied().unwrap_or([0.; 3]);
            let key = (old.id, offset.map(f32::to_bits));
            let route = cache.entry(key).or_insert_with(|| {
                let mut route = old.clone();
                route.id = Uuid::new_v4();
                for point in &mut route.points {
                    point[0] += offset[0];
                    point[1] += offset[1];
                    point[2] += offset[2];
                }
                route
            });
            motion.route = route.id;
        }
        let unused: Vec<AnimationRoute> = old_routes
            .into_values()
            .filter(|route| !referenced.contains(&route.id))
            .collect();
        let used: HashSet<Uuid> = timeline.motions.iter().map(|motion| motion.route).collect();
        let mut routes = unused;
        routes.extend(cache.into_values().filter(|route| used.contains(&route.id)));
        timeline.routes = routes;

        let mut min = Vec3::splat(f32::INFINITY);
        let mut max = Vec3::splat(f32::NEG_INFINITY);
        let roots: HashSet<Uuid> = self.actor_roots().iter().map(|track| track.id).collect();
        if !roots.is_empty() {
            if let Some(sampler) = AnimationSampler::new(self) {
                for tick in 0..=self.duration {
                    let poses = sampler.sample(tick as f32);
                    for root in &roots {
                        if let Some(pose) = poses.get(root) {
                            min = min.min(pose.position);
                            max = max.max(pose.position);
                        }
                    }
                }
            }
        }
        if min.is_finite() && max.is_finite() {
            let width = ((max.x.abs().max(min.x.abs()) + 1.5) * 2.).ceil();
            let depth = ((max.z.abs().max(min.z.abs()) + 1.5) * 2.).ceil();
            let height = (max.y.max(0.) + 2.).ceil();
            self.stage = AnimationStage {
                width: width.clamp(24., STAGE_MAX_SIZE),
                depth: depth.clamp(24., STAGE_MAX_SIZE),
                height: height.clamp(12., STAGE_MAX_SIZE),
                chunks: None,
                floor_y: None,
            };
        }
        self.scene_version = ANIMATION_SCENE_VERSION;
    }
}

fn seed_pose(frames: &mut Vec<Keyframe>, id: Uuid) {
    if !frames.iter().any(|frame| frame.actor == Some(id)) {
        frames.push(Keyframe {
            actor: Some(id),
            ..Default::default()
        });
    }
}

#[derive(Clone, Copy, Default)]
pub struct AnimationPose {
    pub position: Vec3,
    pub rotation: Quat,
}

impl AnimationPose {
    pub fn angles(self) -> [f32; 2] {
        let [yaw, pitch, _] = self.euler();
        [yaw, pitch]
    }

    pub fn euler(self) -> [f32; 3] {
        let (yaw, pitch, roll) = self.rotation.to_euler(EulerRot::YXZ);
        [-yaw.to_degrees(), pitch.to_degrees(), roll.to_degrees()]
    }
}

pub struct AnimationSampler<'a> {
    timeline: &'a AnimationTimeline,
    frames: HashMap<Uuid, Vec<&'a Keyframe>>,
    curves: HashMap<Uuid, RouteCurve>,
}

impl<'a> AnimationSampler<'a> {
    pub fn new(animation: &'a AnimationConfig) -> Option<Self> {
        let timeline = animation.timeline.as_ref()?;
        let curves = timeline
            .routes
            .iter()
            .map(|route| (route.id, RouteCurve::new(route)))
            .collect();
        let mut frames = HashMap::<_, BTreeMap<_, _>>::new();
        for frame in &animation.keyframes {
            if let Some(actor) = frame.actor {
                frames.entry(actor).or_default().insert(frame.tick, frame);
            }
        }
        Some(Self {
            timeline,
            curves,
            frames: frames
                .into_iter()
                .map(|(id, frames)| (id, frames.into_values().collect()))
                .collect(),
        })
    }

    pub fn sample(&self, tick: f32) -> HashMap<Uuid, AnimationPose> {
        let tracks: HashMap<_, _> = self
            .timeline
            .tracks
            .iter()
            .map(|track| (track.id, track))
            .collect();
        let mut result = HashMap::new();
        let mut visiting = HashSet::new();
        for track in &self.timeline.tracks {
            self.world_pose(track, &tracks, tick, &mut result, &mut visiting);
        }
        result
    }

    pub fn local(&self, id: Uuid, tick: f32) -> Option<AnimationPose> {
        let track = self.timeline.tracks.iter().find(|track| track.id == id)?;
        let mut pose = self.local_pose(track, tick);
        pose.position -= Vec3::from_array(track.offset);
        Some(pose)
    }

    fn world_pose(
        &self,
        track: &AnimationTrack,
        tracks: &HashMap<Uuid, &AnimationTrack>,
        tick: f32,
        poses: &mut HashMap<Uuid, AnimationPose>,
        visiting: &mut HashSet<Uuid>,
    ) -> AnimationPose {
        if let Some(&pose) = poses.get(&track.id) {
            return pose;
        }
        if !visiting.insert(track.id) {
            return AnimationPose::default();
        }
        let mut pose = self.local_pose(track, tick);
        if track.parent.is_none() {
            if let Some(motion) = self
                .timeline
                .motions
                .iter()
                .find(|motion| motion.track == track.id && route_span(motion, tick).is_some())
            {
                if let Some(curve) = self.curves.get(&motion.route) {
                    if let Some((position, yaw)) = sample_motion(motion, curve, tick) {
                        // Scene routes are absolute stage coordinates. The
                        // actor's layout offset only positions non-route poses.
                        pose.position = position;
                        if motion.orient {
                            if let Some(yaw) = yaw {
                                let (_, pitch, roll) = pose.rotation.to_euler(EulerRot::YXZ);
                                pose.rotation = Quat::from_euler(
                                    EulerRot::YXZ,
                                    -(yaw + motion.heading).to_radians(),
                                    pitch,
                                    roll,
                                );
                            }
                        }
                    }
                }
            }
        }
        if let Some(parent) = track.parent.and_then(|id| tracks.get(&id)) {
            let parent = self.world_pose(parent, tracks, tick, poses, visiting);
            pose.position = parent.position + parent.rotation * pose.position;
            pose.rotation = parent.rotation * pose.rotation;
        }
        visiting.remove(&track.id);
        poses.insert(track.id, pose);
        pose
    }

    fn local_pose(&self, track: &AnimationTrack, tick: f32) -> AnimationPose {
        let offset = Vec3::from_array(track.offset);
        let scene_yaw = track
            .scene
            .as_ref()
            .filter(|_| track.parent.is_none())
            .map(|scene| Quat::from_rotation_y(-scene.base_yaw.to_radians()))
            .unwrap_or(Quat::IDENTITY);
        let Some(frames) = self.frames.get(&track.id) else {
            return AnimationPose {
                position: offset,
                rotation: scene_yaw,
            };
        };
        let next = frames.partition_point(|frame| frame.tick as f32 <= tick);
        let from = frames[next.saturating_sub(1)];
        let to = frames.get(next).copied().unwrap_or(from);
        let fraction = if from.tick == to.tick {
            0.
        } else {
            ((tick - from.tick as f32) / (to.tick - from.tick) as f32).clamp(0., 1.)
        };
        let t = self.timeline.easing.evaluate(fraction);
        let rotation = |frame: &Keyframe| {
            let [yaw, pitch] = frame.rotation.map(f32::to_radians);
            Quat::from_euler(EulerRot::YXZ, -yaw, pitch, frame.roll.to_radians())
        };
        AnimationPose {
            position: offset
                + Vec3::from_array(from.position).lerp(Vec3::from_array(to.position), t),
            rotation: scene_yaw * rotation(from).slerp(rotation(to), t),
        }
    }
}

impl AnimationConfig {
    /// Sample a track at `tick` into a pose key. This is the single insertion
    /// rule for both the animation workspace and the model studio: inserting a
    /// key never silently changes the pose that was already visible there.
    pub fn sampled_key(&self, track: Uuid, tick: u32) -> Option<Keyframe> {
        let pose = AnimationSampler::new(self)?.local(track, tick as f32)?;
        let [yaw, pitch, roll] = pose.euler();
        Some(Keyframe {
            actor: Some(track),
            tick,
            position: pose.position.to_array(),
            rotation: [yaw, pitch],
            roll,
            ..Default::default()
        })
    }

    pub fn insert_pose_key(&mut self, track: Uuid, tick: u32) -> bool {
        if self
            .keyframes
            .iter()
            .any(|frame| frame.actor == Some(track) && frame.tick == tick)
        {
            return false;
        }
        let Some(frame) = self.sampled_key(track, tick) else {
            return false;
        };
        self.keyframes.push(frame);
        self.keyframes.sort_by_key(|frame| frame.tick);
        true
    }

    pub fn keyframe_at(&self, track: Uuid, tick: u32) -> Option<&Keyframe> {
        self.keyframes
            .iter()
            .find(|frame| frame.actor == Some(track) && frame.tick == tick)
    }

    pub fn keyframe_at_mut(&mut self, track: Uuid, tick: u32) -> Option<&mut Keyframe> {
        self.keyframes
            .iter_mut()
            .find(|frame| frame.actor == Some(track) && frame.tick == tick)
    }

    /// Structural validation shared by the editor and the data-pack compiler.
    /// Content identifiers (sounds and broadcasts) are checked by the packer.
    pub fn validate_timeline(&self) -> Result<()> {
        let timeline = self
            .timeline
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("动画缺少时间轴"))?;
        ensure!((1..=72_000).contains(&self.duration), "动画总时长无效");
        self.stage.validate()?;
        let tracks: HashMap<_, _> = timeline
            .tracks
            .iter()
            .map(|track| (track.id, track))
            .collect();
        ensure!(tracks.len() == timeline.tracks.len(), "动画对象 ID 重复");
        let mut routes = HashSet::new();
        for route in &timeline.routes {
            ensure!(routes.insert(route.id), "路线 ID 重复");
            ensure!(
                route.points.len() >= 2
                    && route.points.iter().flatten().all(|value| value.is_finite()),
                "路线“{}”至少需要两个有效路径点",
                route.name
            );
            ensure!(
                route.points.windows(2).any(|pair| {
                    Vec3::from_array(pair[0]).distance(Vec3::from_array(pair[1])) > 0.0001
                }) || route.closed
                    && Vec3::from_array(*route.points.last().unwrap())
                        .distance(Vec3::from_array(route.points[0]))
                        > 0.0001,
                "路线“{}”没有长度",
                route.name
            );
        }
        for track in &timeline.tracks {
            ensure!(
                track.offset.iter().all(|value| value.is_finite()),
                "动画偏移量无效"
            );
            let mut parent = track.parent;
            let mut depth = 0;
            while let Some(id) = parent {
                depth += 1;
                ensure!(
                    id != track.id && depth <= tracks.len(),
                    "动画对象的父子关系存在循环"
                );
                parent = tracks.get(&id).context("动画对象的父级已删除")?.parent;
            }
        }
        let mut motion_ids = HashSet::new();
        for motion in &timeline.motions {
            ensure!(motion_ids.insert(motion.id), "路线片段 ID 重复");
            ensure!(
                tracks.contains_key(&motion.track),
                "路线片段引用了已删除的对象"
            );
            ensure!(
                tracks[&motion.track].parent.is_none(),
                "路线只能设置在根对象上"
            );
            ensure!(
                !matches!(
                    tracks[&motion.track].subject,
                    AnimationSubject::HumanoidPart(..)
                ),
                "人形关节不能作为路线根对象"
            );
            let route = timeline
                .routes
                .iter()
                .find(|route| route.id == motion.route)
                .context("路线片段引用的路线已删除")?;
            ensure!(motion.duration > 0, "路线片段时长必须大于零");
            ensure!(
                motion
                    .start
                    .checked_add(motion.duration)
                    .is_some_and(|end| end <= self.duration),
                "路线片段超出时间轴"
            );
            ensure!(motion.heading.is_finite(), "路线朝向偏移无效");
            ensure!(
                motion.mode != AnimationRouteMode::Loop || route.closed,
                "只有闭合路线才能循环"
            );
            for other in &timeline.motions {
                if other.id == motion.id || other.track != motion.track {
                    continue;
                }
                let a0 = motion.start;
                let a1 = motion.start + motion.duration;
                let b0 = other.start;
                let b1 = other.start + other.duration;
                ensure!(
                    a1 < b0 || b1 < a0,
                    "同一对象的路线片段重叠（{}–{} 与 {}–{}）",
                    a0,
                    a1,
                    b0,
                    b1
                );
            }
        }
        let mut cue_ids = HashSet::new();
        for cue in &timeline.cues {
            ensure!(cue_ids.insert(cue.id), "时间轴操作 ID 重复");
            ensure!(cue.tick <= self.duration, "时间轴操作超出总时长");
            ensure!(
                cue.target.is_none_or(|id| tracks.contains_key(&id)),
                "时间轴操作引用了已删除的对象"
            );
            match &cue.action {
                AnimationOperation::Visible { .. } => {
                    ensure!(cue.target.is_some(), "显示/隐藏操作需要选择对象");
                }
                AnimationOperation::Sound {
                    sound,
                    volume,
                    pitch,
                    ..
                } => {
                    ensure!(!sound.trim().is_empty(), "声音资源 ID 不能为空");
                    ensure!(
                        volume.is_finite() && pitch.is_finite() && *volume >= 0. && *pitch > 0.,
                        "声音参数无效"
                    );
                }
                AnimationOperation::Broadcast { channel } => {
                    ensure!(!channel.trim().is_empty(), "广播名不能为空");
                }
            }
        }
        for frame in &self.keyframes {
            ensure!(
                frame.tick <= self.duration
                    && frame.actor.is_none_or(|id| tracks.contains_key(&id)),
                "动画关键帧超出时间轴或引用了已删除的对象"
            );
            ensure!(
                frame
                    .position
                    .iter()
                    .chain(&frame.rotation)
                    .chain(std::iter::once(&frame.roll))
                    .all(|value| value.is_finite()),
                "关键帧的坐标或旋转无效"
            );
        }
        Ok(())
    }

    /// Every actor origin must stay inside the stage at every performance tick,
    /// including smooth-route overshoot and loop boundaries. This calls the
    /// exact sampler used by preview and playback.
    pub fn validate_stage(&self) -> Result<()> {
        self.stage.validate()?;
        let roots = self.actor_roots();
        if roots.is_empty() {
            return Ok(());
        }
        let sampler =
            AnimationSampler::new(self).ok_or_else(|| anyhow::anyhow!("动画缺少时间轴"))?;
        for tick in 0..=self.duration {
            let poses = sampler.sample(tick as f32);
            for root in &roots {
                let Some(pose) = poses.get(&root.id) else {
                    continue;
                };
                if !self.stage.contains(pose.position) {
                    if self.stage.chunks.is_some() {
                        bail!(
                            "演员“{}”在 tick {} 离开舞台区域：位置 ({:.2}, {:.2}, {:.2})，允许 X {:.2}..{:.2}、Y 0..{:.2}、Z {:.2}..{:.2}；请扩大舞台或调整运动",
                            root.name,
                            tick,
                            pose.position.x,
                            pose.position.y,
                            pose.position.z,
                            -self.stage.half_x(),
                            self.stage.half_x(),
                            self.stage.height,
                            -self.stage.half_z(),
                            self.stage.half_z()
                        );
                    }
                    bail!(
                        "演员“{}”在 tick {} 位置无效或超出垂直舞台高度：({:.2}, {:.2}, {:.2})，允许 Y 0..{:.2}（横向未限制）",
                        root.name,
                        tick,
                        pose.position.x,
                        pose.position.y,
                        pose.position.z,
                        self.stage.height
                    );
                }
            }
        }
        Ok(())
    }

    pub fn add_route(&mut self, track: Uuid) -> Option<Uuid> {
        let timeline = self.timeline.as_mut()?;
        if !timeline
            .tracks
            .iter()
            .any(|candidate| candidate.id == track)
        {
            return None;
        }
        let route = AnimationRoute {
            name: format!("路线 {}", timeline.routes.len() + 1),
            ..Default::default()
        };
        let route_id = route.id;
        timeline.routes.push(route);
        Some(route_id)
    }

    pub fn add_motion(&mut self, track: Uuid, route: Uuid) -> Option<Uuid> {
        let start = self
            .timeline
            .as_ref()?
            .motions
            .iter()
            .filter(|motion| motion.track == track)
            .map(|motion| motion.start + motion.duration + 1)
            .max()
            .unwrap_or(0)
            .min(self.duration.saturating_sub(1));
        let duration = (self.duration - start).max(1);
        let motion = AnimationMotion {
            track,
            route,
            start,
            duration,
            mode: AnimationRouteMode::Once,
            ..Default::default()
        };
        let id = motion.id;
        self.timeline.as_mut()?.motions.push(motion);
        Some(id)
    }

    pub fn add_cue(&mut self, tick: u32, target: Option<Uuid>) -> Uuid {
        let cue = AnimationCue {
            tick: tick.min(self.duration),
            target,
            ..Default::default()
        };
        let id = cue.id;
        self.timeline
            .get_or_insert_with(AnimationTimeline::default)
            .cues
            .push(cue);
        id
    }
}

/// The sampled route used by both the viewport and compiled playback.
pub struct RouteCurve {
    pub points: Vec<Vec3>,
    cumulative: Vec<f32>,
    length: f32,
}

impl RouteCurve {
    pub fn new(route: &AnimationRoute) -> Self {
        let source: Vec<Vec3> = route
            .points
            .iter()
            .map(|point| Vec3::from_array(*point))
            .collect();
        let mut points = Vec::new();
        if source.len() >= 2 {
            let segment_count = if route.closed {
                source.len()
            } else {
                source.len() - 1
            };
            let steps = if route.smooth { 24 } else { 1 };
            for segment in 0..segment_count {
                let (p0, p1, p2, p3) = curve_control_points(&source, route.closed, segment);
                let count = if segment + 1 == segment_count && route.closed {
                    steps
                } else {
                    steps
                };
                for step in 0..count {
                    let t = step as f32 / steps as f32;
                    points.push(if route.smooth {
                        catmull_rom(p0, p1, p2, p3, t)
                    } else {
                        p1.lerp(p2, t)
                    });
                }
            }
            if route.closed {
                points.push(points[0]);
            } else {
                points.push(*source.last().unwrap());
            }
        }
        let mut cumulative = Vec::with_capacity(points.len());
        let mut length = 0.;
        for (index, point) in points.iter().enumerate() {
            if index > 0 {
                length += point.distance(points[index - 1]);
            }
            cumulative.push(length);
        }
        Self {
            points,
            cumulative,
            length,
        }
    }

    pub fn length(&self) -> f32 {
        self.length
    }

    /// Return the position at normalized arc-length `u`. The optional yaw is
    /// in Minecraft degrees (`0` faces +Z, `90` faces -X).
    pub fn sample(&self, u: f32, reverse: bool) -> Option<(Vec3, Option<f32>)> {
        if self.points.len() < 2 {
            return self.points.first().copied().map(|point| (point, None));
        }
        if self.length <= f32::EPSILON {
            return Some((self.points[0], None));
        }
        let target = u.clamp(0., 1.) * self.length;
        let right = self
            .cumulative
            .partition_point(|distance| *distance < target);
        let right = right.clamp(1, self.points.len() - 1);
        let left = right - 1;
        let span = self.cumulative[right] - self.cumulative[left];
        let fraction = if span > f32::EPSILON {
            (target - self.cumulative[left]) / span
        } else {
            0.
        };
        let position = self.points[left].lerp(self.points[right], fraction.clamp(0., 1.));
        let mut direction = self.points[right] - self.points[left];
        if direction.length_squared() <= 1e-10 {
            for start in (0..left).rev() {
                let candidate = self.points[left] - self.points[start];
                if candidate.length_squared() > 1e-10 {
                    direction = candidate;
                    break;
                }
            }
        }
        if reverse {
            direction = -direction;
        }
        let yaw = (direction.x.abs() + direction.z.abs() > 1e-5)
            .then(|| direction.z.atan2(direction.x).to_degrees() - 90.);
        Some((position, yaw))
    }

    pub fn preview_points(&self, samples: usize) -> Vec<Vec3> {
        if self.points.is_empty() {
            return Vec::new();
        }
        (0..=samples.max(1))
            .filter_map(|index| {
                self.sample(index as f32 / samples.max(1) as f32, false)
                    .map(|p| p.0)
            })
            .collect()
    }
}

fn curve_control_points(points: &[Vec3], closed: bool, segment: usize) -> (Vec3, Vec3, Vec3, Vec3) {
    let count = points.len();
    let at = |index: isize| -> Vec3 {
        if closed {
            points[index.rem_euclid(count as isize) as usize]
        } else if index < 0 {
            points[0] * 2. - points[1.min(count - 1)]
        } else if index as usize >= count {
            points[count - 1] * 2. - points[count - 2]
        } else {
            points[index as usize]
        }
    };
    (
        at(segment as isize - 1),
        at(segment as isize),
        at(segment as isize + 1),
        at(segment as isize + 2),
    )
}

fn catmull_rom(p0: Vec3, p1: Vec3, p2: Vec3, p3: Vec3, t: f32) -> Vec3 {
    let t2 = t * t;
    let t3 = t2 * t;
    0.5 * ((2. * p1)
        + (-p0 + p2) * t
        + (2. * p0 - 5. * p1 + 4. * p2 - p3) * t2
        + (-p0 + 3. * p1 - 3. * p2 + p3) * t3)
}

fn route_span(motion: &AnimationMotion, tick: f32) -> Option<f32> {
    if motion.duration == 0 || tick < motion.start as f32 {
        return None;
    }
    let elapsed = tick - motion.start as f32;
    (elapsed <= motion.duration as f32).then(|| elapsed / motion.duration as f32)
}

fn sample_motion(
    motion: &AnimationMotion,
    curve: &RouteCurve,
    tick: f32,
) -> Option<(Vec3, Option<f32>)> {
    let raw = route_span(motion, tick)?.clamp(0., 1.);
    let (u, reverse) = match motion.mode {
        AnimationRouteMode::Once => (motion.easing.evaluate(raw), false),
        AnimationRouteMode::Loop => (motion.easing.evaluate(raw).rem_euclid(1.), false),
        AnimationRouteMode::PingPong => {
            let phase = raw * 2.;
            if phase <= 1. {
                (motion.easing.evaluate(phase), false)
            } else {
                (1. - motion.easing.evaluate(phase - 1.), true)
            }
        }
    };
    curve.sample(u, reverse)
}

impl Meta {
    pub fn animation_presets(&self) -> impl Iterator<Item = (&Entry, &AnimationPreset)> {
        self.entries
            .iter()
            .filter(|entry| matches!(entry.kind, Kind::Block | Kind::Creature))
            .flat_map(|entry| {
                entry
                    .animation_presets
                    .iter()
                    .map(move |preset| (entry, preset))
            })
    }
}

#[cfg(test)]
mod route_tests {
    use super::*;

    fn config(
        track: &AnimationTrack,
        route: AnimationRoute,
        motion: AnimationMotion,
    ) -> (AnimationConfig, Uuid, Uuid) {
        let track_id = track.id;
        let route_id = route.id;
        let mut motion = motion;
        motion.track = track_id;
        motion.route = route_id;
        let config = AnimationConfig {
            duration: 30,
            timeline: Some(AnimationTimeline {
                tracks: vec![track.clone()],
                routes: vec![route],
                motions: vec![motion],
                ..Default::default()
            }),
            ..Default::default()
        };
        (config, track_id, route_id)
    }

    #[test]
    fn route_replaces_root_motion_and_can_face_the_travel_direction() {
        let track = AnimationTrack::new(
            "Actor",
            AnimationSubject::Block("minecraft:stone".into()),
            None,
        );
        let route = AnimationRoute {
            points: vec![[0., 0., 0.], [4., 0., 0.]],
            smooth: false,
            ..Default::default()
        };
        let motion = AnimationMotion {
            start: 0,
            duration: 20,
            orient: true,
            ..Default::default()
        };
        let (mut config, track_id, _) = config(&track, route, motion);
        config.keyframes.push(Keyframe {
            actor: Some(track_id),
            tick: 10,
            position: [99., 0., 0.],
            rotation: [45., 10.],
            ..Default::default()
        });
        config.duration = 30;
        config.timeline.as_mut().unwrap().motions[0].duration = 20;
        config.validate_timeline().unwrap();
        let sampler = AnimationSampler::new(&config).unwrap();
        let middle = sampler.sample(10.)[&track_id];
        assert!((middle.position - Vec3::new(2., 0., 0.)).length() < 0.001);
        let [yaw, pitch, _] = middle.euler();
        assert!((yaw - -90.).abs() < 0.001, "yaw was {yaw}");
        assert!((pitch - 10.).abs() < 0.001, "pitch was {pitch}");
        // Route geometry, not the keyed X channel, wins during the span.
        assert!((middle.position.x - 99.).abs() > 1.);
        let after = sampler.sample(25.)[&track_id];
        assert!((after.position - Vec3::new(99., 0., 0.)).length() < 0.001);
    }

    #[test]
    fn closed_loops_wrap_and_pingpong_reverses_without_teleporting() {
        let track = AnimationTrack::new(
            "Actor",
            AnimationSubject::Block("minecraft:stone".into()),
            None,
        );
        let route = AnimationRoute {
            points: vec![[0., 0., 0.], [4., 0., 0.], [4., 0., 4.], [0., 0., 4.]],
            closed: true,
            smooth: false,
            ..Default::default()
        };
        let motion = AnimationMotion {
            start: 0,
            duration: 20,
            mode: AnimationRouteMode::Loop,
            orient: true,
            ..Default::default()
        };
        let (config, track_id, _) = config(&track, route.clone(), motion);
        config.validate_timeline().unwrap();
        let sampler = AnimationSampler::new(&config).unwrap();
        let start = sampler.sample(0.)[&track_id];
        let quarter = sampler.sample(5.)[&track_id];
        let wrap = sampler.sample(20.)[&track_id];
        assert!((quarter.position - Vec3::new(4., 0., 0.)).length() < 0.01);
        assert!((wrap.position - start.position).length() < 0.01);
        // Ping-pong walks to the end and back instead of wrapping forward.
        let mut ping = config.clone();
        ping.timeline.as_mut().unwrap().routes[0].closed = false;
        let p = &mut ping.timeline.as_mut().unwrap().motions[0];
        p.mode = AnimationRouteMode::PingPong;
        let ping = AnimationSampler::new(&ping).unwrap();
        let end = ping.sample(10.)[&track_id];
        let back = ping.sample(20.)[&track_id];
        assert!((end.position - Vec3::new(0., 0., 4.)).length() < 0.01);
        assert!((back.position - start.position).length() < 0.01);
    }

    #[test]
    fn route_validation_rejects_overlaps_and_open_loops() {
        let track = AnimationTrack::new(
            "Actor",
            AnimationSubject::Block("minecraft:stone".into()),
            None,
        );
        let route = AnimationRoute::default();
        let motion = AnimationMotion {
            start: 0,
            duration: 20,
            mode: AnimationRouteMode::Loop,
            ..Default::default()
        };
        let (mut config, _, _) = config(&track, route.clone(), motion);
        assert!(config.validate_timeline().is_err());
        config.timeline.as_mut().unwrap().motions[0].mode = AnimationRouteMode::Once;
        config.validate_timeline().unwrap();
        let mut duplicate = config.timeline.as_ref().unwrap().motions[0].clone();
        duplicate.id = Uuid::new_v4();
        duplicate.start = 20;
        config.timeline.as_mut().unwrap().motions.push(duplicate);
        assert!(config.validate_timeline().is_err());
    }

    #[test]
    fn legacy_sounds_become_typed_cues_and_commands_never_survive_upgrade() {
        let mut config = AnimationConfig {
            duration: 20,
            timeline: Some(AnimationTimeline {
                tracks: vec![AnimationTrack::new(
                    "Actor",
                    AnimationSubject::Block("minecraft:stone".into()),
                    None,
                )],
                ..Default::default()
            }),
            keyframes: vec![Keyframe {
                actor: None,
                tick: 4,
                sound: "minecraft:entity.pig.ambient".into(),
                command: "say must not run".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        assert!(config.upgrade(&[]));
        assert!(config.keyframes[0].sound.is_empty());
        assert!(config.keyframes[0].command.is_empty());
        let timeline = config.timeline.as_ref().unwrap();
        assert_eq!(timeline.cues.len(), 1);
        assert!(matches!(
            timeline.cues[0].action,
            AnimationOperation::Sound { ref sound, .. } if sound == "minecraft:entity.pig.ambient"
        ));
        assert!(!serde_json::to_string(&config)
            .unwrap()
            .contains("must not run"));
    }

    #[test]
    fn scene_routes_are_absolute_and_cleared_after_their_span() {
        let mut track = AnimationTrack::new(
            "Actor",
            AnimationSubject::Block("minecraft:stone".into()),
            None,
        );
        track.offset = [3., 0., 0.];
        track.scene = Some(SceneActor::default());
        let route = AnimationRoute {
            points: vec![[-2., 0., 0.], [2., 0., 0.]],
            smooth: false,
            ..Default::default()
        };
        let (mut config, track_id, _) = config(&track, route, AnimationMotion::default());
        config.duration = 30;
        config.timeline.as_mut().unwrap().motions[0].duration = 20;
        config.stage.width = 24.;
        config.validate_stage().unwrap();
        let sampler = AnimationSampler::new(&config).unwrap();
        let middle = sampler.sample(10.)[&track_id];
        assert!((middle.position - Vec3::new(0., 0., 0.)).length() < 0.001);
        config.timeline.as_mut().unwrap().motions.clear();
        let idle = AnimationSampler::new(&config).unwrap().sample(25.)[&track_id];
        assert!((idle.position - Vec3::new(3., 0., 0.)).length() < 0.001);
    }

    #[test]
    fn duplicate_actor_copies_channels_and_routes_without_sharing_mutation() {
        let root = AnimationTrack::new(
            "Actor",
            AnimationSubject::Block("minecraft:stone".into()),
            None,
        );
        let child = AnimationTrack::new(
            "Hat",
            AnimationSubject::Item("minecraft:diamond".into()),
            Some(root.id),
        );
        let root_id = root.id;
        let route = AnimationRoute {
            points: vec![[0., 0., 0.], [2., 0., 0.]],
            smooth: false,
            ..Default::default()
        };
        let motion = AnimationMotion {
            track: root_id,
            route: route.id,
            duration: 20,
            ..Default::default()
        };
        let cue = AnimationCue {
            target: Some(root_id),
            action: AnimationOperation::Visible { visible: false },
            ..Default::default()
        };
        let mut config = AnimationConfig {
            duration: 20,
            timeline: Some(AnimationTimeline {
                tracks: vec![root, child],
                routes: vec![route],
                motions: vec![motion],
                cues: vec![cue],
                ..Default::default()
            }),
            keyframes: vec![Keyframe {
                actor: Some(root_id),
                tick: 5,
                ..Default::default()
            }],
            ..Default::default()
        };
        let copy = config.duplicate_actor(root_id).unwrap();
        assert_ne!(copy, root_id);
        let timeline = config.timeline.as_ref().unwrap();
        assert_eq!(timeline.tracks.len(), 4);
        assert_eq!(config.actor_descendants(copy).len(), 2);
        assert_eq!(config.keyframes.len(), 2);
        assert_eq!(timeline.motions.len(), 2);
        assert_eq!(timeline.cues.len(), 2);
        assert_eq!(timeline.cues[1].target, Some(copy));
        assert_ne!(timeline.motions[0].route, timeline.motions[1].route);
        let original_route = timeline.motions[0].route;
        let copied_route = timeline.motions[1].route;
        assert!(config.remove_actor(copy));
        assert!(config
            .timeline
            .as_ref()
            .unwrap()
            .tracks
            .iter()
            .any(|track| track.id == root_id));
        assert!(config
            .timeline
            .as_ref()
            .unwrap()
            .routes
            .iter()
            .any(|route| route.id == original_route));
        assert!(!config
            .timeline
            .as_ref()
            .unwrap()
            .routes
            .iter()
            .any(|route| route.id == copied_route));
        assert_eq!(config.actor_roots().len(), 1);
    }

    #[test]
    fn stage_validation_reports_the_actor_tick_and_axis() {
        let track = AnimationTrack::new(
            "Runner",
            AnimationSubject::Block("minecraft:stone".into()),
            None,
        );
        let route = AnimationRoute {
            points: vec![[0., 0., 0.], [12., 0., 0.]],
            smooth: false,
            ..Default::default()
        };
        let (mut config, _, _) = config(&track, route, AnimationMotion::default());
        config.stage = AnimationStage {
            width: 16.,
            depth: 16.,
            height: 8.,
            chunks: Some(StageChunks {
                min: [-1, -1],
                max: [-1, -1],
            }),
            floor_y: Some(0),
        };
        let error = config.validate_stage().unwrap_err().to_string();
        assert!(error.contains("Runner"));
        assert!(error.contains("离开舞台区域"));
        config.stage.chunks = Some(StageChunks {
            min: [-1, -1],
            max: [0, -1],
        });
        config.validate_stage().unwrap();
    }

    #[test]
    fn old_offset_route_is_rewritten_to_the_same_absolute_path() {
        let mut track = AnimationTrack::new(
            "Actor",
            AnimationSubject::Block("minecraft:stone".into()),
            None,
        );
        track.offset = [2., 0., 0.];
        let route = AnimationRoute {
            points: vec![[0., 0., 0.], [2., 0., 0.]],
            smooth: false,
            ..Default::default()
        };
        let mut config = AnimationConfig {
            duration: 20,
            timeline: Some(AnimationTimeline {
                tracks: vec![track.clone()],
                routes: vec![route.clone()],
                motions: vec![AnimationMotion {
                    track: track.id,
                    route: route.id,
                    duration: 20,
                    ..Default::default()
                }],
                ..Default::default()
            }),
            ..Default::default()
        };
        config.scene_version = 0;
        assert!(config.upgrade(&[]));
        let timeline = config.timeline.as_ref().unwrap();
        let migrated = &timeline.routes[0];
        assert_eq!(migrated.points, vec![[2., 0., 0.], [4., 0., 0.]]);
        let pose = AnimationSampler::new(&config).unwrap().sample(10.)[&track.id];
        assert!((pose.position - Vec3::new(3., 0., 0.)).length() < 0.001);
        assert!(config.scene_version >= ANIMATION_SCENE_VERSION);
    }
}
