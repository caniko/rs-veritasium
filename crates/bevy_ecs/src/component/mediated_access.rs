use alloc::{vec::Vec};

use bevy_platform::collections::HashMap;
use bevy_ptr::Ptr;

use crate::{
    component::{Component, ComponentId, MediatedMutable},
    entity::Entity,
    resource::Resource,
};

/// Marks a component whose mutable access must be mediated by
/// [`MediatedMut`](crate::system::MediatedMut).
///
/// Use cases include audit trails, save systems, undo/redo, time travel,
/// debugging, and multi-process replication.
///
/// `#[derive(MediatedAccess)]` also implements [`Component`] with mediated
/// mutability. Do not combine it with `#[derive(Component)]` on the same type.
pub trait MediatedAccess: Component<Mutability = MediatedMutable> {}

/// A type-erased encoder that serializes a mediated component's current value to
/// bytes for capture.
///
/// Registered through [`MediatedCapture::register_encoder`] keyed by the
/// component's [`ComponentId`]. The pointer passed to the encoder is guaranteed
/// to reference the component the id refers to.
///
/// # Safety
///
/// The registered function must only be invoked with a [`Ptr`] that references a
/// live value of the component type the encoder was registered for. The engine
/// upholds this by only invoking the encoder keyed by a component's own id with a
/// pointer to that component.
pub type MediatedEncoder = for<'a> unsafe fn(Ptr<'a>) -> Vec<u8>;

/// One captured in-place mutation of a mediated component: the entity, the
/// engine [`ComponentId`], and the post-mutation value bytes produced by the
/// registered [`MediatedEncoder`].
#[derive(Debug, Clone)]
pub struct MediatedRecord {
    /// The entity whose mediated component was mutated.
    pub entity: Entity,
    /// The engine component id of the mutated component.
    pub component_id: ComponentId,
    /// The post-mutation value, as produced by the registered encoder.
    pub post_image: Vec<u8>,
}

/// World-resident sink for mediated mutation capture.
///
/// [`MediatedMut`](crate::system::MediatedMut) deposits a [`MediatedRecord`] here
/// (deferred, at `ApplyDeferred`) on every safe in-place mutation of a mediated
/// component whose [`ComponentId`] has a registered [`MediatedEncoder`]. A
/// downstream library (for example a replication crate) registers the encoders,
/// then drains [`captured`](Self::drain_captured) at a sync point.
///
/// The engine guarantees completeness only because `MediatedMut` is the sole safe
/// in-place writer of a mediated component and exposes no bare `&mut`/`Mut<T>`.
#[derive(Resource, Default)]
pub struct MediatedCapture {
    encoders: HashMap<ComponentId, MediatedEncoder>,
    captured: Vec<MediatedRecord>,
}

impl MediatedCapture {
    /// Registers the encoder used to capture the post-image of the component
    /// identified by `component_id`.
    pub fn register_encoder(&mut self, component_id: ComponentId, encoder: MediatedEncoder) {
        self.encoders.insert(component_id, encoder);
    }

    /// Returns the registered encoder for `component_id`, if any.
    pub fn encoder(&self, component_id: ComponentId) -> Option<MediatedEncoder> {
        self.encoders.get(&component_id).copied()
    }

    /// Appends a batch of captured records (used by `MediatedMut`'s deferred flush).
    pub fn extend_captured(&mut self, records: impl IntoIterator<Item = MediatedRecord>) {
        self.captured.extend(records);
    }

    /// Drains all captured records in deposit order.
    pub fn drain_captured(&mut self) -> impl Iterator<Item = MediatedRecord> + '_ {
        self.captured.drain(..)
    }

    /// Whether any records are pending drain.
    pub fn has_captured(&self) -> bool {
        !self.captured.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use crate::{component::MediatedAccess, world::World};

    #[test]
    fn mediated_access_derive_compiles() {
        #[derive(MediatedAccess)]
        struct Audited;

        fn assert_mediated<T: MediatedAccess>() {}
        assert_mediated::<Audited>();

        let mut world = World::new();
        let component_id = world.register_component::<Audited>();
        let component_info = world
            .components()
            .get_info(component_id)
            .expect("registered component info should exist");

        assert!(component_info.mediated_access());
        assert!(component_info.mutable());
    }
}
