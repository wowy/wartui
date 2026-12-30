---
paths:
  - "crates/wartui-proto/src/fleet.rs"
  - "crates/wartui-proto/src/plan/**"
  - "crates/wartui-proto/src/node.rs"
  - "crates/wartui-proto/tests/integration/fleet.rs"
  - "firmware/p4-bridge/src/fleet.rs"
  - "firmware/node/src/**"
  - "crates/wartui-core/src/engine/**"
  - "crates/wartui-core/src/ota.rs"
  - "crates/wartui-app/src/session.rs"
  - "crates/wartui-app/src/view/**"
  - "crates/wartui-app/src/ops/**"
  - "crates/wartui/src/channels.rs"
  - "crates/wartui/src/scan.rs"
---

# The fleet planner

The invariants of the plan: who authors an assignment, who is in it, and how it is delivered. Each
is enforced in one place and explained there at length. The claim is here so an edit stops; follow
the pointer before changing the rule.

- **The P4's planner is the only author of an assignment.** There is no operator override, no
  per-node mode and no flag: `wartui_proto::fleet::Fleet` decides what every node scans and sends
  every `Assign` and `Stop`, and the host authors no node record but an update's and a run's
  `Recalibrate` to a deaf node, neither of which touches the plan. Nor does the P4's own
  `Recalibrate` after each boot of a node, which its calibration sequence authors
  (`crates/wartui-proto/src/calibrate.rs`). That is what lets the fleet table
  and the store read a node's share as the plan's without asking who put it there. It has four
  inputs, all the bridge's: the pool, kept in NVS and set by `SetPool`; the planner and its sparse
  node count, kept in NVS and set by `SetPlanner`; the scan mode, set by `StartScan { bluetooth }`
  and `StopScan`, or by a linked phone's session, in Wi-Fi or Bluetooth mode, stopped too by a
  `Begin` the P4 takes for its own image, and kept nowhere; and a linked phone's channel list, which
  outranks the pool while the phone holds it and is kept nowhere. Which node scans Bluetooth is its
  pick, not an input. The host's `Command::SetPool`, `SetPlanner` and `StopScan`, and a run's
  `StartScan`, only ask, and the engine believes what the next `Status` or `Fleet` report says. →
  `crates/wartui-proto/src/fleet.rs` `//!`; `crates/wartui-core/src/engine/scan.rs` `//!`
- **Only heartbeating nodes are assignable or in the plan.** The P4 plans by slot: a member is a
  present slot that has heartbeated within `fleet::HEARTBEAT_TIMEOUT_MS` (20 s), and its
  assignment goes to that slot. A slot the P4 counts absent leaves the members at once, until its
  next heartbeat, and its share goes at the cut that follows (`fleet::REGROUP_MS`). The timeout is the backstop for a node that answers the bus but has stopped
  heartbeating. The host mirrors the rule for the view with the same 20 s, dropping a node on the
  first `Status` that shows its slot absent (`crates/wartui-core/src/engine/mod.rs`, `on_bus`,
  `is_assignable`). `stale`, `not found`, `no heartbeat` and
  silence are deliberately distinct states, and `SCAN_CHANNELS` order is load-bearing: never sort
  or deduplicate it, because those indices *are* the wire format.
- **A node is only in the plan once it has said what it is.** The P4 makes a slot a member only on a
  heartbeat that decodes, speaks `bus::NODE_VERSION` (its major and minor) and does not say its
  radio is off (`Capabilities::radio_off`). A body that does not decode is read for its MAC alone
  and leaves the slot out at once, and a heartbeat from another MAC than the slot's last starts the
  slot afresh. `FleetEngine::is_assignable` mirrors this for the view, and also refuses a node whose
  heartbeats carry no `bus::Capabilities` yet: `None` means only that nothing but a sighting has
  been heard from that slot — an ordinary few seconds in the life of a node about to be perfectly
  drivable. A share cut for a node that has not said what it is is a share that may be nobody's.
- **Fourteen nodes maximum** (`plan::MAX_NODES`), the node bus's slots (`bus::MAX_SLOTS`): seven
  per bus on the 14-node carrier, and none without a carrier (`bus::NodeBoard`). The P4 plans by
  slot (`bus::Slot`, `A1` to `B7`). The host keys a node's run state by its slot, which every frame
  carries, and learns the slot's MAC from its heartbeat; a heartbeat naming another MAC starts the
  slot afresh. That is another board after a carrier power cycle: nodes do not move or change
  while the carrier is powered, so a move under power gets no handling (AGENTS.md § "Handle what
  normal operation produces"). The operator reads a slot through its board's label, `N1` up on a
  carrier, and the store keeps the bus name.
- **Delivery is the P4's, and delivery is not adoption.** The planner takes a send as reaching
  its node only on the bus ack of the transfer that carried it, never on a successful enqueue.
  Every heartbeat carries the epoch the node holds, or 0 for none. A node adopts an assignment
  only when its epoch differs from the one it holds, so re-sending an identical one is
  acknowledged and silently discarded. If a node's heartbeat reports an epoch other than its want
  while nothing is in flight, the record did not land after all, and the planner re-sends it
  under the same epoch on that heartbeat rather than waiting. The planner never deals a node the
  epoch its heartbeat says it already holds (`fleet::next_epoch`), because a P4 that reboots under
  running nodes restarts its counter while they keep theirs. The host sees no delivery of the P4's
  sends: it reads a node as holding its share when its latest live heartbeat carries the epoch
  the last `Fleet` report gives that slot.
  → `crates/wartui-proto/src/fleet.rs` `//!`, `next_epoch`;
  `crates/wartui-core/src/engine/snapshot.rs`, `NodeView::adopted`
- **`IndexRun` describes a *pool*, never the shape of an assignment.** An assignment is a
  `ChannelSet` naming any subset of `SCAN_CHANNELS`, so `plan_with` deals a `ChannelSet`, the
  pool's channels or a phone's list, through the fleet's `Dealer` rather than steering around run
  boundaries. The plan has no phases; it changes when membership, the scan mode, the
  Bluetooth pick, the pool, a phone's list or the planner changes, and at no other time
  (`Fleet::settle`). A membership change, and the pick it moves, waits up to `fleet::REGROUP_MS`
  so a group of joins or leaves costs one cut; every other change cuts at once.
- **The planner deals only to a slot that is sniffing**, and what no slot can take comes back in
  `Plan::unreachable` rather than being dealt anyway. A `Job::Bluetooth` slot takes nothing, so a
  fleet whose one member held the scan would report the whole pool, and the P4 gives Bluetooth to
  no member below two.
  → `crates/wartui-proto/src/plan/mod.rs`, `plan_with`; `crates/wartui/README.md` § "Choosing channels"
- **Channel 14 is in no pool and is never dealt**, and stays in the scan table because that table's
  indices are the wire format. → `crates/wartui-proto/src/plan/channels.rs`, `UNSUPPORTED_INDEX`
- **At most one node scans Bluetooth, by default none does, and it is that node's whole job.**
  `ASSIGN_FLAG_BLE` is never a property of the flashed firmware. Whether a node scans Bluetooth is
  the operator's choice of scan mode, made as a capture starts and held for the run
  (`SessionConfig::bluetooth`: `wartui run`'s scan pop-up or `--scan`, the Pager's and the phone's
  two Start items), or `wartui scan start --bluetooth` with no run attached; which node is the
  P4's pick: none below two members, so a lone node keeps Wi-Fi, the current pick while it stays a
  member, and else the highest member slot.
  The node holding it is dealt no channels and is counted in `Plan::node_count` anyway, because
  that reports the fleet size the plan was cut for rather than a census of who is sniffing. An
  empty `ChannelSet` is sent only with the flag beside it; without it, a node told to scan nothing
  parks while the fleet believes it is sweeping, and `Plan::assign_for` refuses to build that
  frame.
  → `crates/wartui-proto/src/plan/mod.rs`, `Job` / `Plan::channels_for` / `assign_for`;
  `crates/wartui-proto/src/fleet.rs`, `pick_bluetooth`; `docs/phase-2-findings.md`
- **The P4 pumps its planner after every input.** Each heartbeat, presence change, host command
  and tick is followed at once by pulling every record the core owes into its downlink. A
  `StopScan` pumped only after the `StartScan` behind it loses its `Stop` to the new `Assign`, and
  the nodes keep their dedup rings across the restart. A delivery outcome, answered inside a
  borrow of the downlinks, only wakes the driver to pump once the borrow is released.
  → `firmware/p4-bridge/src/fleet.rs` `//!`
- **Send ids split at `fleet::BRIDGE_ID` (`0x8000`) and `fleet::CALIBRATE_ID` (`0xFF00`).** The
  planner's ids run between the two, and its counter wraps below the second. The calibration
  sequence's run from the second up. The outcomes of each go to it alone. The host's ids stay below
  the first and their outcomes go to the host, and to the sequence, which waits for the host's own
  `Recalibrate`. A host id at or above the first would never be answered to the host.
  → `firmware/p4-bridge/src/fleet.rs`, `answer`; `crates/wartui-core/src/ota.rs`, `Ids::take`
- **A stop drains no downlink.** Draining would discard an update's queued records with the
  planner's, and delivery toward a node is strictly in order, so a `Stop` lands after any `Assign`
  queued ahead of it. → `firmware/p4-bridge/src/fleet.rs` `//!`
