//! Builds an application-specific audit trail on top of restricted writes.
//!
//! `RestrictedMut<AccountBalance>` is the only safe mutable path. This example's
//! policy emits its own event after each authorized write, and an observer turns
//! those events into the audit-log shape this application wants.

use bevy::{app::AppExit, prelude::*};

const DELTAS: [i64; 7] = [25, -10, 40, -5, -20, 15, 30];

#[derive(RestrictedAccess)]
struct AccountBalance {
    cents: i64,
}

#[derive(Resource)]
struct Account(Entity);

#[derive(Resource, Default)]
struct AuditTrail(Vec<AuditEntry>);

#[derive(Resource, Default)]
struct Step(usize);

#[derive(Clone)]
struct AuditEntry {
    timestamp: usize,
    entity: Entity,
    before: i64,
    after: i64,
}

#[derive(Event)]
struct BalanceChanged(AuditEntry);

fn main() -> AppExit {
    App::new()
        .init_resource::<AuditTrail>()
        .init_resource::<Step>()
        .set_runner(run_script)
        .add_systems(Startup, setup)
        .add_systems(Update, apply_next_delta)
        .add_observer(record_audit_entry)
        .run()
}

fn run_script(mut app: App) -> AppExit {
    app.finish();
    app.cleanup();

    for _ in 0..=DELTAS.len() {
        app.update();
    }

    let world = app.world_mut();
    let account = world.resource::<Account>().0;
    let balance = world
        .query::<&AccountBalance>()
        .get(world, account)
        .expect("account should have a balance");
    assert_eq!(balance.cents, 575);
    assert_eq!(world.resource::<AuditTrail>().0.len(), DELTAS.len());

    AppExit::Success
}

fn setup(mut commands: Commands) {
    let account = commands.spawn(AccountBalance { cents: 500 }).id();
    commands.insert_resource(Account(account));
}

fn apply_next_delta(
    account: Res<Account>,
    mut step: ResMut<Step>,
    mut balances: RestrictedMut<AccountBalance>,
    mut commands: Commands,
) {
    let Some(delta) = DELTAS.get(step.0).copied() else {
        return;
    };

    let entry = balances
        .modify(account.0, |balance| {
            let before = balance.cents;
            balance.cents += delta;
            AuditEntry {
                timestamp: step.0,
                entity: account.0,
                before,
                after: balance.cents,
            }
        })
        .expect("account should have a balance");

    step.0 += 1;
    commands.trigger(BalanceChanged(entry));
}

fn record_audit_entry(change: On<BalanceChanged>, mut audit: ResMut<AuditTrail>) {
    let entry = change.0.clone();
    println!(
        "audit t={:02} {:?}: {} -> {}",
        entry.timestamp, entry.entity, entry.before, entry.after
    );
    audit.0.push(entry);
}
