#![cfg(feature = "aeronet-bridge")]

use aeronet_bevy_platform::time::Instant;
use aeronet_io::{Session, bytes::Bytes, packet::RecvPacket};
use bevy::prelude::*;
use bevy_replicated::interop::{
    ChannelKind, ChannelSupport, InboundPacketStatus, InboundReplicationPacket, InteropError,
    OutboundReplicationPacket, ReplicationPacketKind, drain_world_outbound_packets,
    receive_inbound_packet,
};
use bevy_replicated::{
    ComponentId, EntityReplicas, OpaqueId, ReliableOrdered, ReplicatedAppExt, ReplicatedComponent,
    ReplicatedPlugin, ReplicationChain, ReplicationIdentity, ReplicationPeerId, Transaction,
    WireError, encode_transaction,
};

const COMPONENT_ID: ComponentId = ComponentId(80_001);
const ENTITY_ID: OpaqueId = OpaqueId::new(1);
const PEER_A: ReplicationPeerId = ReplicationPeerId([0xA1; 32]);
const PEER_B: ReplicationPeerId = ReplicationPeerId([0xB2; 32]);

#[derive(
    bevy::ecs::component::MediatedAccess,
    Debug,
    Clone,
    PartialEq,
    Eq,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[rkyv(derive(Debug))]
struct ReplicatedValue(u32);

impl ReplicatedComponent for ReplicatedValue {
    const COMPONENT_ID: ComponentId = COMPONENT_ID;

    fn encode_payload(&self) -> Result<Vec<u8>, WireError> {
        rkyv::to_bytes::<rkyv::rancor::Error>(self)
            .map(|bytes| bytes.to_vec())
            .map_err(WireError::Encode)
    }

    fn decode_payload(bytes: &[u8]) -> Result<Self, WireError> {
        rkyv::from_bytes::<Self, rkyv::rancor::Error>(bytes).map_err(WireError::Decode)
    }
}

#[test]
fn aeronet_session_round_trips_transaction_to_identical_chain_hashes() {
    let mut peer_a = replicated_app(PEER_A, true);
    let mut peer_b = replicated_app(PEER_B, false);

    peer_a.update();

    let packets = drain_packets(&mut peer_a, ChannelSupport::reliable_ordered_only())
        .expect("aeronet bridge supports the required channel");
    assert!(
        packets
            .iter()
            .all(|packet| packet.kind == ReplicationPacketKind::Transaction)
    );

    let mut outbound = aeronet_session();
    let mut inbound = aeronet_session();
    push_packets(&mut outbound, &packets);
    deliver(&mut outbound, &mut inbound);

    for packet in inbound.recv.drain(..) {
        let status = receive_inbound_packet::<OpaqueId>(
            peer_b.world_mut(),
            InboundReplicationPacket {
                from: PEER_A,
                channel: ChannelKind::ReliableOrdered,
                kind: ReplicationPacketKind::Transaction,
                payload: packet.payload.as_ref(),
            },
            ChannelSupport::reliable_ordered_only(),
        )
        .expect("inbound aeronet packet accepted");
        assert!(matches!(
            status,
            InboundPacketStatus::Transaction(bevy_replicated::ReceiveTransactionStatus::Buffered)
        ));
    }

    peer_a.update();
    peer_b.update();

    assert_eq!(chain_hash(&peer_a), chain_hash(&peer_b));
    assert_eq!(value(&peer_a), 7);
    assert_eq!(value(&peer_b), 7);
}

#[test]
fn unsupported_channel_kind_errors_before_aeronet_send() {
    let mut peer = replicated_app(PEER_A, true);
    peer.update();

    let err = drain_packets(
        &mut peer,
        ChannelSupport {
            reliable_ordered: false,
            reliable_unordered: false,
            unreliable: true,
            tick_buffered: false,
        },
    )
    .expect_err("unsupported required channel is a hard error");

    assert!(matches!(
        err,
        InteropError::UnsupportedChannel {
            required: ChannelKind::ReliableOrdered
        }
    ));
}

#[test]
fn inbound_peer_mapping_must_match_payload_peer() {
    let mut peer = replicated_app(PEER_B, false);
    let transaction = Transaction::new(PEER_A, 0, vec![set_value(5)]);
    let wire_bytes = encode_transaction(&transaction).expect("transaction encodes");

    let err = receive_inbound_packet::<OpaqueId>(
        peer.world_mut(),
        InboundReplicationPacket {
            from: PEER_B,
            channel: ChannelKind::ReliableOrdered,
            kind: ReplicationPacketKind::Transaction,
            payload: &wire_bytes,
        },
        ChannelSupport::reliable_ordered_only(),
    )
    .expect_err("foreign peer mapping mismatch is rejected");

    assert!(matches!(
        err,
        InteropError::PeerMismatch {
            packet_from: PEER_B,
            payload_peer: PEER_A
        }
    ));
}

fn replicated_app(peer_id: ReplicationPeerId, record_local: bool) -> App {
    let mut app = App::new();
    app.add_plugins(ReplicatedPlugin::<OpaqueId>::default());
    <App as ReplicatedAppExt<OpaqueId>>::register_replicated_component::<ReplicatedValue>(&mut app);
    app.world_mut()
        .insert_resource(ReplicationIdentity { peer_id });

    let entity = app.world_mut().spawn(ReplicatedValue(0)).id();
    app.world_mut()
        .resource_mut::<EntityReplicas<OpaqueId>>()
        .bind(entity, ENTITY_ID);

    if record_local {
        app.add_systems(Update, record_local_mutation);
    }

    app
}

fn record_local_mutation(
    replicas: Res<EntityReplicas<OpaqueId>>,
    mut values: bevy::ecs::system::MediatedMut<ReplicatedValue>,
    mut recorded: Local<bool>,
) {
    if *recorded {
        return;
    }
    let entity = replicas
        .entity(ENTITY_ID)
        .expect("local mutation targets a bound entity");
    values
        .modify(entity, |value| value.0 = 7)
        .expect("local mutation targets ReplicatedValue");
    *recorded = true;
}

fn drain_packets(
    app: &mut App,
    support: ChannelSupport,
) -> Result<Vec<OutboundReplicationPacket>, InteropError> {
    drain_world_outbound_packets::<OpaqueId, ReliableOrdered>(app.world_mut(), support)
}

fn aeronet_session() -> Session {
    Session::new(Instant::now(), usize::MAX)
}

fn push_packets(session: &mut Session, packets: &[OutboundReplicationPacket]) {
    for packet in packets {
        assert_eq!(packet.channel, ChannelKind::ReliableOrdered);
        session.send.push(Bytes::from(packet.payload.clone()));
    }
}

fn deliver(outbound: &mut Session, inbound: &mut Session) {
    let now = Instant::now();
    for payload in outbound.send.drain(..) {
        inbound.recv.push(RecvPacket {
            recv_at: now,
            payload,
        });
    }
}

fn chain_hash(app: &App) -> bevy_replicated::ChainHash {
    app.world().resource::<ReplicationChain>().current()
}

fn value(app: &App) -> u32 {
    let entity = app
        .world()
        .resource::<EntityReplicas<OpaqueId>>()
        .entity(ENTITY_ID)
        .expect("entity is bound");
    app.world()
        .get::<ReplicatedValue>(entity)
        .expect("value exists")
        .0
}

fn set_value(value: u32) -> bevy_replicated::Mutation<OpaqueId> {
    bevy_replicated::Mutation::modify(
        ENTITY_ID,
        COMPONENT_ID,
        ReplicatedValue(value)
            .encode_payload()
            .expect("value encodes"),
    )
}
