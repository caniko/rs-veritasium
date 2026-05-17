use alloc::{vec, vec::Vec};

use variadics_please::all_tuples;

use crate::{
    define_label,
    entity::Entity,
    intern::Interned,
    observer::{EdgeTarget, Observer, ObserverEdge},
    schedule::SystemCondition,
};

pub use bevy_ecs_macros::ObserverSet;

define_label!(
    /// Observer sets are tag-like labels that can be used to group observers together.
    ///
    /// They are intended to support observer ordering and shared observer configuration.
    /// Observer set configuration is not yet wired into dispatch; this trait is the
    /// foundation used by the observer storage and builder APIs.
    ///
    /// # Defining new observer sets
    ///
    /// To create a new observer set, use the `#[derive(ObserverSet)]` macro.
    ///
    /// ```
    /// use bevy_ecs::observer::ObserverSet;
    ///
    /// #[derive(ObserverSet, Debug, Clone, PartialEq, Eq, Hash)]
    /// struct GameplayObservers;
    /// ```
    #[diagnostic::on_unimplemented(
        note = "consider annotating `{Self}` with `#[derive(ObserverSet)]`"
    )]
    ObserverSet,
    OBSERVER_SET_INTERNER
);

/// A shorthand for `Interned<dyn ObserverSet>`.
pub type InternedObserverSet = Interned<dyn ObserverSet>;

/// A target that observer ordering edges can point to.
pub trait IntoObserverOrderingTarget<Marker> {
    /// Converts this value into an observer ordering target.
    #[doc(hidden)]
    fn into_observer_ordering_target(self) -> ObserverOrderingTarget;
}

impl IntoObserverOrderingTarget<()> for Entity {
    fn into_observer_ordering_target(self) -> ObserverOrderingTarget {
        ObserverOrderingTarget(EdgeTarget::Entity(self))
    }
}

impl<S: ObserverSet> IntoObserverOrderingTarget<ObserverSetMarker> for S {
    fn into_observer_ordering_target(self) -> ObserverOrderingTarget {
        ObserverOrderingTarget(EdgeTarget::Set(self.intern()))
    }
}

#[doc(hidden)]
pub struct ObserverOrderingTarget(pub(crate) EdgeTarget);

#[doc(hidden)]
pub struct ObserverSetMarker;

/// A collection of observer configurations.
pub struct ObserverConfigs {
    observers: Vec<Observer>,
    chain_edges: Vec<(usize, usize)>,
}

impl ObserverConfigs {
    /// Creates a collection containing a single observer.
    pub fn new(observer: Observer) -> Self {
        Self {
            observers: vec![observer],
            chain_edges: Vec::new(),
        }
    }

    /// Adds all observers in this collection to the given set.
    pub fn in_set<S: ObserverSet>(mut self, set: S) -> Self {
        let set = set.intern();
        for observer in &mut self.observers {
            observer.descriptor.sets.push(set);
        }
        self
    }

    /// Makes every observer in this collection run before the target.
    pub fn before<M>(mut self, target: impl IntoObserverOrderingTarget<M>) -> Self {
        let target = target.into_observer_ordering_target().0;
        for observer in &mut self.observers {
            observer.descriptor.edges.push(ObserverEdge {
                from: EdgeTarget::This,
                to: target.clone(),
            });
        }
        self
    }

    /// Makes every observer in this collection run after the target.
    pub fn after<M>(mut self, target: impl IntoObserverOrderingTarget<M>) -> Self {
        let target = target.into_observer_ordering_target().0;
        for observer in &mut self.observers {
            observer.descriptor.edges.push(ObserverEdge {
                from: target.clone(),
                to: EdgeTarget::This,
            });
        }
        self
    }

    /// Treats this collection as a sequence of observers.
    pub fn chain(mut self) -> Self {
        self.chain_edges
            .extend((1..self.observers.len()).map(|index| (index - 1, index)));
        self
    }

    /// Adds a run condition to each observer in this collection.
    pub fn distributive_run_if<M>(mut self, condition: impl SystemCondition<M> + Clone) -> Self {
        self.observers = self
            .observers
            .into_iter()
            .map(|observer| observer.run_if(condition.clone()))
            .collect();
        self
    }

    pub(crate) fn into_parts(self) -> (Vec<Observer>, Vec<(usize, usize)>) {
        (self.observers, self.chain_edges)
    }

    fn append(&mut self, mut other: ObserverConfigs) {
        let offset = self.observers.len();
        self.observers.append(&mut other.observers);
        self.chain_edges.extend(
            other
                .chain_edges
                .into_iter()
                .map(|(from, to)| (from + offset, to + offset)),
        );
    }
}

/// Types that can be converted into observer configurations.
pub trait IntoObserverConfigs<Marker>: Sized {
    /// Converts this value into observer configurations.
    fn into_configs(self) -> ObserverConfigs;

    /// Adds all observers in this collection to the given set.
    fn in_set<S: ObserverSet>(self, set: S) -> ObserverConfigs {
        self.into_configs().in_set(set)
    }

    /// Makes every observer in this collection run before the target.
    fn before<M>(self, target: impl IntoObserverOrderingTarget<M>) -> ObserverConfigs {
        self.into_configs().before(target)
    }

    /// Makes every observer in this collection run after the target.
    fn after<M>(self, target: impl IntoObserverOrderingTarget<M>) -> ObserverConfigs {
        self.into_configs().after(target)
    }

    /// Treats this collection as a sequence of observers.
    fn chain(self) -> ObserverConfigs {
        self.into_configs().chain()
    }

    /// Adds a run condition to each observer in this collection.
    fn distributive_run_if<M>(self, condition: impl SystemCondition<M> + Clone) -> ObserverConfigs {
        self.into_configs().distributive_run_if(condition)
    }
}

impl<M, O: crate::observer::IntoObserver<M>> IntoObserverConfigs<M> for O {
    fn into_configs(self) -> ObserverConfigs {
        ObserverConfigs::new(self.into_observer())
    }
}

impl IntoObserverConfigs<()> for ObserverConfigs {
    fn into_configs(self) -> ObserverConfigs {
        self
    }
}

#[doc(hidden)]
pub struct ObserverConfigTupleMarker;

macro_rules! impl_into_observer_configs {
    ($(#[$meta:meta])* $(($param: ident, $observer: ident)),*) => {
        $(#[$meta])*
        impl<$($param, $observer),*> IntoObserverConfigs<(ObserverConfigTupleMarker, $($param,)*)> for ($($observer,)*)
        where
            $($observer: IntoObserverConfigs<$param>),*
        {
            #[expect(
                clippy::allow_attributes,
                reason = "We are inside a macro, and as such, `non_snake_case` is not guaranteed to apply."
            )]
            #[allow(
                non_snake_case,
                reason = "Variable names are provided by the macro caller, not by us."
            )]
            fn into_configs(self) -> ObserverConfigs {
                let ($($observer,)*) = self;
                let mut configs = ObserverConfigs {
                    observers: Vec::new(),
                    chain_edges: Vec::new(),
                };
                $(configs.append($observer.into_configs());)*
                configs
            }
        }
    }
}

all_tuples!(
    #[doc(fake_variadic)]
    impl_into_observer_configs,
    1,
    20,
    P,
    O
);

/// A collection of observer set configurations.
pub struct ObserverSetConfigs {
    sets: Vec<InternedObserverSet>,
    chain: bool,
}

impl ObserverSetConfigs {
    /// Treats this collection as a sequence of observer sets.
    pub fn chain(mut self) -> Self {
        self.chain = true;
        self
    }

    pub(crate) fn chain_edges(&self) -> Vec<(InternedObserverSet, InternedObserverSet)> {
        if !self.chain {
            return Vec::new();
        }

        self.sets
            .windows(2)
            .map(|sets| (sets[0], sets[1]))
            .collect()
    }
}

/// Types that can be converted into observer set configurations.
pub trait IntoObserverSetConfigs<Marker>: Sized {
    /// Converts this value into observer set configurations.
    fn into_configs(self) -> ObserverSetConfigs;

    /// Treats this collection as a sequence of observer sets.
    fn chain(self) -> ObserverSetConfigs {
        self.into_configs().chain()
    }
}

impl<S: ObserverSet> IntoObserverSetConfigs<()> for S {
    fn into_configs(self) -> ObserverSetConfigs {
        ObserverSetConfigs {
            sets: vec![self.intern()],
            chain: false,
        }
    }
}

impl IntoObserverSetConfigs<()> for ObserverSetConfigs {
    fn into_configs(self) -> ObserverSetConfigs {
        self
    }
}

#[doc(hidden)]
pub struct ObserverSetConfigTupleMarker;

macro_rules! impl_into_observer_set_configs {
    ($(#[$meta:meta])* $(($param: ident, $set: ident)),*) => {
        $(#[$meta])*
        impl<$($param, $set),*> IntoObserverSetConfigs<(ObserverSetConfigTupleMarker, $($param,)*)> for ($($set,)*)
        where
            $($set: IntoObserverSetConfigs<$param>),*
        {
            #[expect(
                clippy::allow_attributes,
                reason = "We are inside a macro, and as such, `non_snake_case` is not guaranteed to apply."
            )]
            #[allow(
                non_snake_case,
                reason = "Variable names are provided by the macro caller, not by us."
            )]
            fn into_configs(self) -> ObserverSetConfigs {
                let ($($set,)*) = self;
                let mut sets = Vec::new();
                $(
                    let config = $set.into_configs();
                    sets.extend(config.sets);
                )*
                ObserverSetConfigs { sets, chain: false }
            }
        }
    }
}

all_tuples!(
    #[doc(fake_variadic)]
    impl_into_observer_set_configs,
    1,
    20,
    P,
    S
);

#[cfg(test)]
mod tests {
    use super::{IntoObserverSetConfigs, ObserverSet};

    #[test]
    fn test_derive_observer_set() {
        #[derive(ObserverSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
        struct Smoke;

        assert_eq!(Smoke.intern(), Smoke.intern());
    }

    #[test]
    fn observer_set_tuple_chain_configures_edges() {
        #[derive(ObserverSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
        struct A;

        #[derive(ObserverSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
        struct B;

        #[derive(ObserverSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
        struct C;

        let configs = (A, B, C).chain();

        assert_eq!(
            configs.chain_edges(),
            alloc::vec![(A.intern(), B.intern()), (B.intern(), C.intern())],
        );
    }
}
