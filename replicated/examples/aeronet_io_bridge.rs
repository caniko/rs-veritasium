//! Minimal `aeronet_io` bridge built only on the public interop convention.
//!
//! The bridge wraps replication wire bytes in a one-byte frame kind. The
//! transaction and chain-hash payloads themselves remain the exact rkyv bytes
//! produced by `bevy_replicated`; Aeronet is only the byte-session queue.

use aeronet_io::{bytes::Bytes, packet::RecvPacket, Session};
use bevy_replicated::interop::{
    ChannelKind, InboundReplicationPacket, OutboundReplicationPacket,
    OwnedInboundReplicationPacket, ReplicationPacketKind,
};
use bevy_replicated::ReplicationPeerId;

const FRAME_TRANSACTION: u8 = 1;
const FRAME_CHAIN_HASH_REPORT: u8 = 2;

pub fn push_outbound(session: &mut Session, packet: &OutboundReplicationPacket) {
    let mut frame = Vec::with_capacity(packet.payload.len() + 1);
    frame.push(kind_byte(packet.kind));
    frame.extend_from_slice(&packet.payload);
    session.send.push(Bytes::from(frame));
}

pub fn decode_inbound(
    from: ReplicationPeerId,
    channel: ChannelKind,
    packet: &RecvPacket,
) -> Option<OwnedInboundReplicationPacket> {
    let (kind, payload) = packet.payload.split_first()?;
    Some(OwnedInboundReplicationPacket {
        from,
        channel,
        kind: packet_kind(*kind)?,
        payload: payload.to_vec(),
    })
}

pub fn borrowed(packet: &OwnedInboundReplicationPacket) -> InboundReplicationPacket<'_> {
    packet.as_borrowed()
}

fn kind_byte(kind: ReplicationPacketKind) -> u8 {
    match kind {
        ReplicationPacketKind::Transaction => FRAME_TRANSACTION,
        ReplicationPacketKind::ChainHashReport => FRAME_CHAIN_HASH_REPORT,
    }
}

fn packet_kind(kind: u8) -> Option<ReplicationPacketKind> {
    match kind {
        FRAME_TRANSACTION => Some(ReplicationPacketKind::Transaction),
        FRAME_CHAIN_HASH_REPORT => Some(ReplicationPacketKind::ChainHashReport),
        _ => None,
    }
}

fn main() {}
