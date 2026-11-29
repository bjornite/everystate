# TWAMP Light, checked with everystate

Analysis of [getCUJO/twamp-light](https://github.com/getCUJO/twamp-light) at
`fcda9cb58eb9d63a229b62f2e81df54e1bc4a116` (v1.4.4, 2026-11-16). The tree was
cloned only to read it and to build the client and server for the live checks.
It is not vendored here, and nothing was opened against that repository or
against upstream everystate.

The tool is a TWAMP Light sender and a stateless reflector (RFC 5357 Appendix I,
RFC 8762 stateless mode). The question this note answers is which states of
that implementation violate the contract below, which states the code can
never reach, and what has to be true of the delays for each bad state to
happen. Probabilities are for two illustrative delay laws, so that a condition
can be evaluated on a path. They are not a measurement of a network, and they
are not a recommended timeout.

Reproduce with `python3 analysis/twamp-light/run.py`. Model checks and the ΔQ
numbers need everystate (a `target/release/everystate` binary, or the
WebAssembly build already in this repository). The live section also needs
the twamp-light binaries in `TWAMP_CLIENT` and `TWAMP_SERVER` (the script
looks in `/tmp/twamp-build/` if those are unset). `--no-live` skips that
section. `--traces 0` prints the analytic ΔQ without the Monte Carlo sample.

## Contract

A **probe** is one successful `sendmsg` of a test packet. The sender's
sequence number is the loop index, starting at 0 and increasing by 1.

A probe is **answered** when one reply, matched by that sequence, is folded
in before the loss timeout and exactly one RTT sample is recorded. It is
**lost** when the timeout fires with no such reply and exactly one loss is
recorded. Every probe is eventually one or the other, and never both, and
never twice.

Matching uses the sender sequence. A duplicate reply does not change the
classification and does not count as another probe. A reply that arrives
after the timeout stays a single loss. Under a client clock that does not
step backward between the send stamp and the receive stamp, the client RTT
is non-negative and is not a wrapped `uint64`. A one-way delay that comes
out negative because the two clocks differ is reported as "not comparable",
not as a multi-year positive number and not as a loss. Packets the client
is willing to send are reflected. Two targets do not share one accounting
row. The digest's loss counter counts probes, and it uses the same timeout
the user passed with `-t`.

This is the contract of a round-trip loss and delay measurement. It is the
reading of RFC 5357 §4.2.1 and Appendix I, RFC 8762 §4 (stateless mode can
see round-trip loss only), and the usual IPPM waiting-time rule (RFC 2680,
RFC 7679): a packet that arrives after the wait is lost, once.

What the reflector must remember between packets, for this contract: nothing.
Appendix I says a reflector with no session state copies the sender's
sequence number into the reflected Sequence Number, and RFC 8762 §4 says the
same thing and draws the consequence that only round-trip loss is visible.
`Server::craftReflectorPacket` does that copy
([Server.cpp:172](https://github.com/getCUJO/twamp-light/blob/fcda9cb58eb9d63a229b62f2e81df54e1bc4a116/src/server/Server.cpp#L172)
and
[line 178](https://github.com/getCUJO/twamp-light/blob/fcda9cb58eb9d63a229b62f2e81df54e1bc4a116/src/server/Server.cpp#L178)).
`TwampReflect_Copy.cfg` checks `Copied` and holds (19 states). The independent
counter of RFC 5357 §4.2.1 is a different mode. `StepsByOne` fails on the copy
implementation; that failure is the Appendix I exception, not a defect. A
stateful counter is reachable in the other configuration and does step by one.

The client state that the accounting actually needs between packets:

- `collator_started`, the sender's next index, and `sent_packets` (one per
  successful `sendmsg`, so two targets double it while the index does not).
- `received_packets`, which counts datagrams, including duplicates.
- The collator's deque of open rows, oldest at the front. A row is the
  sequence id, which of the four timestamps have been seen, and the time the
  row was created. That creation time, not the send timestamp, is what the
  timeout is measured from
  ([Client.cpp:285](https://github.com/getCUJO/twamp-light/blob/fcda9cb58eb9d63a229b62f2e81df54e1bc4a116/src/client/Client.cpp#L285)
  and
  [line 329](https://github.com/getCUJO/twamp-light/blob/fcda9cb58eb9d63a229b62f2e81df54e1bc4a116/src/client/Client.cpp#L329)).
- Whether the sender has finished, and `time(nullptr)` at that moment. The
  receiver's loop compares that coarse clock with `-t`.

Payload bytes, TOS, TTL and the t-digest are not inputs to these properties.
The t-digest is an output of the classification.

With three restrictions that the code does not have — the collator is started
before any send and the flag is read reliably, a duplicate is not counted, a
reply after classification is ignored — the contract holds for a session of
two probes. `TwampAccount.cfg` checks that: 80 distinct states, and under weak
fairness on send, expire, pop, give-up and finish the collator always reaches
a stopped state in which every probe is answered or lost exactly once. The
ranking function is the number of probes not yet classified. Each pop or
expire decreases it, and the three restrictions stop a new row from being
born afterwards. The threads terminate either way. Without the restrictions
they can terminate while a probe is still unclassified, which is the failure
of classification, not an infinite loop. `num_samples = 0` and `runtime = 0`
together are an intentional infinite send loop
([Client.cpp:221](https://github.com/getCUJO/twamp-light/blob/fcda9cb58eb9d63a229b62f2e81df54e1bc4a116/src/client/Client.cpp#L221));
the model is a finite session.

## Illegal states

Each of these is a TLC invariant that fails, with the shortest trace the
checker found. "Confirmed" means a run of the C++ client at the commit above
reached the same state. The driver is `run.py`.

### 1. A late reply is a second loss

`NoDoubleCount` fails in `TwampAccount_DoubleLoss.cfg` (35 states, depth 7).

The collator pops the oldest incomplete row when its age exceeds `-t` and
counts one loss on every series
([Client.cpp:405-410](https://github.com/getCUJO/twamp-light/blob/fcda9cb58eb9d63a229b62f2e81df54e1bc4a116/src/client/Client.cpp#L405)).
`process_observation` looks the id up in the deque and, not finding it,
creates a new row
([Client.cpp:283-310](https://github.com/getCUJO/twamp-light/blob/fcda9cb58eb9d63a229b62f2e81df54e1bc4a116/src/client/Client.cpp#L283)).
The new row has the reply timestamps and no `CLIENT_SEND` (that observation
was consumed with the first row), so it can never look complete. One timeout
later it is counted as a loss again.

Trace, shortened to the status of probe 0:

1. Collator starts. Send probe 0. The row is `{send}`.
2. The reflector emits the reply. It is in flight, not yet read.
3. `Expire`. Probe 0 is `lost`. The deque is empty.
4. `Read`. The id is unknown, so a ghost row opens.
5. `Expire`. Probe 0 is `loss2`.

One probe, one reply, two loss records. The same shape happens for a
duplicate that arrives after a successful pop (`ghostA` then `ansLoss`): one
sample and one loss.

**Confirmed.** Four probes, `-t 1`, replies held 1.5 s, `--print-format raw
--print-digest`. The digest reported Packets sent 4, Packets lost 5. Packet
id 0 had two raw rows, one with `client_receive = 0` and one with
`client_send = 0`. Severity: high for any run that uses the collator (raw,
clockcorrected, json, or `--print-lost-packets`). The default legacy format
does not run the collator, so this state is unreachable there (see below).

### 2. A duplicate reply makes the receiver drop a different probe

`NoStolen` fails in `TwampAccount_DupSteal.cfg` (188 states, depth 11).

`handleReflectorPacket` increments `received_packets` for every datagram
([Client.cpp:628](https://github.com/getCUJO/twamp-light/blob/fcda9cb58eb9d63a229b62f2e81df54e1bc4a116/src/client/Client.cpp#L628)).
The receiver loop exits when sending has finished and
`received_packets >= sent_packets`
([Client.cpp:261](https://github.com/getCUJO/twamp-light/blob/fcda9cb58eb9d63a229b62f2e81df54e1bc4a116/src/client/Client.cpp#L261)).
`awaitAndHandleResponse` reads one datagram and returns
([Client.cpp:513](https://github.com/getCUJO/twamp-light/blob/fcda9cb58eb9d63a229b62f2e81df54e1bc4a116/src/client/Client.cpp#L513)),
so the loop condition is checked between datagrams. A duplicate occupies one
slot of `sent_packets`. The probe that has not been read yet is left in the
socket, and the collator later expires its send row as a loss.

Trace:

1. Send probe 0. Emit two copies of its reply.
2. Read the first copy. The row is complete (`both`). Send probe 1. Emit its reply.
3. Read the second copy of probe 0. `recvCount` is now 2, which equals the
   number sent, and sending has finished, so the receiver stops. Probe 1 was
   not read (`reads = 0`) even though a reply exists.
4. Pop probe 0 as answered. Expire probe 1 as lost.

**Confirmed.** Two probes, 50 ms apart, `-t 3`. The reflector waited until
both sends had finished, delivered probe 0's reply twice, and delivered
probe 1's reply 1.5 s later, inside the 3 s timeout. The digest reported
Packets sent 2, Packets lost 1. The raw row for id 1 had `client_receive = 0`.
The reflector log contains `delayed 1`, so the reply was sent. Severity:
high on any path that duplicates (a second route, a reflector that answers
twice, a capture replay). It does not depend on the RTT being large.

The receiver cannot stop before sending finishes. `StopAfterSend` holds in
the fixed model, and the loop condition is
`sending_completed == 0 || (received < sent && ...)`. The duplicate has to
be the read that meets the count after `sending_completed` is set. A
duplicate that is drained while the sender is still going does not, by
itself, close the socket. That is why the repro waits for both sends.

### 3. A clock offset turns a received probe into a digest loss

`DigestCountsLoss` fails in `TwampSkew_Offset.cfg`. `NoWrappedRtt` fails in
`TwampTime_Step.cfg` for a backward step of the client clock.

`aggregateRawData` subtracts timestamps as `uint64`
([Client.cpp:388](https://github.com/getCUJO/twamp-light/blob/fcda9cb58eb9d63a229b62f2e81df54e1bc4a116/src/client/Client.cpp#L388)).
A negative mathematical difference wraps to about 2^64 nanoseconds.
`sqa_stats_add_sample` then treats any delay strictly above 15 seconds as a
loss and leaves it out of the latency distribution
([simple-qoo.c:11](https://github.com/getCUJO/qoo-c/blob/575e1944df8340f8a6f805dd141126e9aaee9b62/src/simple-qoo.c#L11)
and
[lines 60-64](https://github.com/getCUJO/qoo-c/blob/575e1944df8340f8a6f805dd141126e9aaee9b62/src/simple-qoo.c#L60)).
The digest RTT is the sum of the two one-way differences
([Client.cpp:415](https://github.com/getCUJO/twamp-light/blob/fcda9cb58eb9d63a229b62f2e81df54e1bc4a116/src/client/Client.cpp#L415)),
not `client_receive - client_send`. One wrapped leg makes that sum a loss too.

The legacy printer uses a signed subtraction for the one-way columns and the
client clock alone for RTT
([Client.cpp:558-564](https://github.com/getCUJO/twamp-light/blob/fcda9cb58eb9d63a229b62f2e81df54e1bc4a116/src/client/Client.cpp#L558)),
and it sets Sync to `N` when either one-way delay is negative
([Client.cpp:737](https://github.com/getCUJO/twamp-light/blob/fcda9cb58eb9d63a229b62f2e81df54e1bc4a116/src/client/Client.cpp#L737)).
The same timestamps are a sane client RTT on the legacy line and a loss in
the digest. The 15 second threshold is not `-t`. Nothing in the client
writes it. `NotReclassified` holds for `-t 10` and fails for `-t 16`: an RTT
of 16 seconds is inside the collator's wait and outside the library's
threshold, so a slow but accepted reply is stored as a loss. `-t` is a
`uint8`, so 16 is a legal value. The default 10 does not hit this comparison
for a real RTT. A wrapped difference hits it for any `-t`.

**Confirmed** for the wrap path. A one-shot reflector copied the client's
timestamp and subtracted one NTP second from the server stamps. All four raw
timestamps were nonzero (the probe was received and the row was complete)
and the digest reported Packets sent 1, Packets lost 1. Severity: high
whenever the two clocks differ by more than the one-way delay, which is the
normal case without PTP or a shared NTP source tight to a few milliseconds.
The 16-second threshold mismatch is the same `add_sample` branch; it was
model-checked and not run as a 16 second wait.

A backward step of the client clock between the two client stamps wraps the
legacy RTT as well, because that subtraction is also `uint64`. The condition
is that the step is larger than the time between the stamps. `TwampTime.cfg`
holds when the client clock only moves forward.

### 4. Two targets share one row

`NoAlias` and `Balances` fail in the `TwampMulti` configs.

`sendPacket` sends one index to every target and increments `sent_packets`
per `sendmsg`
([Client.cpp:434-453](https://github.com/getCUJO/twamp-light/blob/fcda9cb58eb9d63a229b62f2e81df54e1bc4a116/src/client/Client.cpp#L434)).
`runSenderThread` enqueues one `CLIENT_SEND` for that index. Both replies
carry the same sequence, so the collator folds them into one row. The first
complete reply is enough to pop it as a single sample. The second reply
either overwrites the timestamps or, if the row has already been popped,
opens the ghost of finding 1.

**Confirmed.** Two local servers, `-n 1`. The digest reported Packets sent 2,
Packets lost 0, and there was one raw row, id 0. One of the two transmissions
is not in the result at all. Severity: high if more than one address is
passed. The README shows that the client accepts several addresses in one
invocation. No particular delay is required. If the second reply arrives
after the pop, finding 1 is reached as well.

### 5. The server drops the largest payload the client sends

`Reflected` fails in `TwampSize_Drop.cfg`. The trace is one step: length
1472 (reflected) then 1473 (not).

`TST_PKT_SIZE` is 1472
([packets.h](https://github.com/getCUJO/twamp-light/blob/fcda9cb58eb9d63a229b62f2e81df54e1bc4a116/include/packets.h#L11)).
The client accepts 42..1473
([main_client.cpp:26-33](https://github.com/getCUJO/twamp-light/blob/fcda9cb58eb9d63a229b62f2e81df54e1bc4a116/src/client/main_client.cpp#L26)).
The server's buffer is `sizeof(ClientPacket)`, and a truncated datagram is
not reflected
([Server.cpp:104-108](https://github.com/getCUJO/twamp-light/blob/fcda9cb58eb9d63a229b62f2e81df54e1bc4a116/src/server/Server.cpp#L104)).
RFC 5357 §4.2.1 says the reflector transmits a packet in response to each
packet received. `HeaderFits` holds: the 42-byte header the code builds fits
in the client's minimum payload. RFC 5357's unauthenticated header is 41
bytes plus padding; the extra byte is the Sender TOS octet this
implementation always writes, and the project's own test pins the size at 42.

**Confirmed.** `-l 1472` was reflected and the digest reported 0 lost.
`-l 1473` made the server print `Datagram too large for buffer: truncated`
and the digest reported 1 lost. The default payload list stops at 1400, so
the default invocation does not hit this. Severity: medium, and only at the
top of the advertised range. There is no delay condition.

### 6. A send the collator never recorded

`Classified` fails in `TwampAccount_EarlySend.cfg` and
`TwampAccount_Startup.cfg`. `HonestLoss` fails in
`TwampAccount_MissedSend.cfg`.

`main` starts the sender thread and only then calls `runCollatorThread`
([main_client.cpp:136-140](https://github.com/getCUJO/twamp-light/blob/fcda9cb58eb9d63a229b62f2e81df54e1bc4a116/src/client/main_client.cpp#L136)).
The sender enqueues `CLIENT_SEND` only when `collator_started != 0`
([Client.cpp:240](https://github.com/getCUJO/twamp-light/blob/fcda9cb58eb9d63a229b62f2e81df54e1bc4a116/src/client/Client.cpp#L240)).
The flag is a plain `int`, written at
[Client.cpp:353](https://github.com/getCUJO/twamp-light/blob/fcda9cb58eb9d63a229b62f2e81df54e1bc4a116/src/client/Client.cpp#L353)
with no atomic and no mutex. Two ways into the same state:

- **Early send.** The sender passes the check before the flag is set. The
  trace is Send, Send, StartCollator, Finish. Both probes are `skipped`, the
  deque is empty, and the collator exits because sending has finished. They
  are never classified.
- **Stale read.** The flag is already set and the sender still reads 0.
  Same end state. The trace starts the collator first, then Send leaves the
  probe `skipped`.

If a reply arrives for a skipped probe, `Read` opens a row that has reply
timestamps and no send, and `Expire` counts it as a loss (`HonestLoss`). A
successful round trip is stored as a loss, and the RTT is not recorded,
because `aggregateRawData` requires `CLIENT_SEND` for the sample branch.

**Confirmed as a property of the source, not observed in a short run.** Ten
localhost runs with `-i 0` (so the sender does not sleep) all recorded a
`CLIENT_SEND` and zero losses. On this host the main thread reached
`collator_started = 1` before the sender thread passed the check, which is
what `usleep(0)` yielding makes likely. The window is the time from thread
creation to that store, against the sender's first sleep plus `sendmsg`. A
constant inter-packet delay of tens of milliseconds makes the early send
unreachable relative to a start that takes a few milliseconds. The stale
read is a data race; whether a particular compiler reloads the `int` is not
something the model decides. Severity: medium where the first sleep is
shorter than collator startup (a small exponential draw, or a stalled main
thread), low for the default 200 ms mean with a constant delay.

### 7. The JSON duration wraps when nothing comes back

`DurationSane` fails in `TwampJson.cfg`. One step: a probe was sent, no
reply was stamped, `JsonLog` subtracts
([Client.cpp:958](https://github.com/getCUJO/twamp-light/blob/fcda9cb58eb9d63a229b62f2e81df54e1bc4a116/src/client/Client.cpp#L958)).
`last_packet_received` stays 0. The `uint64` difference wraps.

**Confirmed.** One probe, no reflector, `-t 1`, `--print-format raw -j`.
The file's `qualityattenuationaggregate.duration` was 1.665×10^10 seconds.
That is `(2^64 - first_send_ns) / 10^9`, not a session length. Severity:
medium for the JSON output, and only when no reply was received. The
condition is exactly that.

### 8. The SENT column is not packets sent

`SentColumnHonest` fails in `TwampColumns.cfg`.

With `--print-lost-packets`, `populateMetricData` sets the SENT column from
`stats->number_of_samples` of the forward-delay statistic
([Client.cpp:591](https://github.com/getCUJO/twamp-light/blob/fcda9cb58eb9d63a229b62f2e81df54e1bc4a116/src/client/Client.cpp#L591))
and the header says SENT
([Client.cpp:709](https://github.com/getCUJO/twamp-light/blob/fcda9cb58eb9d63a229b62f2e81df54e1bc4a116/src/client/Client.cpp#L709)).
`number_of_samples` counts digest records. The receiver prints the line on
its own thread, usually before the collator has updated the statistic, and
the statistic is not synchronised with that read. Severity: low. It misleads
a reader of the CSV. It does not by itself change the digest. Confirmed by
the assignment; not a separate timed run.

### 9. Expiring a row in the middle of one reply records a sample and a loss

`NoFwdSampleAndLoss` fails in `TwampPartial_Split.cfg` (21 states, depth 7)
and holds when the three reply observations are enqueued in one step
(`TwampPartial.cfg`, 13 states).

`handleReflectorPacket` enqueues SERVER_SEND, then SERVER_RECEIVE, then
CLIENT_RECEIVE, each under its own lock
([Client.cpp:644-646](https://github.com/getCUJO/twamp-light/blob/fcda9cb58eb9d63a229b62f2e81df54e1bc4a116/src/client/Client.cpp#L644)).
The collator expires a row only when the queue is empty. If it runs after
the second enqueue has been folded and before the third is pushed, and the
row is already older than `-t`, `aggregateRawData` sees client-send and
server-receive, so it records a forward sample, then sees that the four
timestamps are not all present, so it counts a loss on every series, and
the RTT it adds is just that forward leg.

Trace: Arm (the row is already past the timeout), enqueue and fold
SERVER_SEND, enqueue and fold SERVER_RECEIVE, queue empty, Expire.
`fwdSamples = 1`, `lossRecords = 1`, `cliRecv` still false.

**The interleaving is in the source. It was not reproduced in a run.** The
window is a few instructions wide, and only when the row is already eligible
to expire, which means the reply itself is late. Severity: low. The
late-reply ghost of finding 1 is the robust form of the same idea; this one
also corrupts the forward series with both a sample and a loss.

## Unreachable states

These are invariants that hold, or code that has no caller. Holding means
the bad value does not appear in the model under the stated bounds.

- **Wrong probe id, against this reflector.** The client files a reply under
  `ReflectorPacket.seq_number`
  ([Client.cpp:626](https://github.com/getCUJO/twamp-light/blob/fcda9cb58eb9d63a229b62f2e81df54e1bc4a116/src/client/Client.cpp#L626)),
  not under `sender_seq_number`. With this reflector the two fields are
  equal, and `Matched` holds (`TwampCorrelate_Copy.cfg`, 4 states). Against
  a stateful reflector the first reflection of probe 1 is filed under id 0
  (`TwampCorrelate_Counter.cfg`, one step: `who[0] = 2`). RFC 8762 §1 says
  TWAMP Light interoperability was left underspecified, and §4 defines the
  sender sequence as the field that still matches in both modes. Keying on
  `sender_seq_number` would be right for both, because in stateless mode the
  fields are copies. This state is unreachable for the pair of programs in
  this repository, and reachable as soon as the peer keeps its own counter.
  Severity if that peer is used: high. The timestamps inside the packet are
  the other probe's, so the RTT mixes two probes' send times.
- **An independent reflector sequence.** There is no counter in
  `craftReflectorPacket`. `StepsByOne` is unreachable for this server. That
  is what Appendix I requires of a stateless reflector. A duplicate arrival
  is reflected again, with the same sequence. The server keeps no set of
  seen ids. Restarting it changes nothing about later replies.
- **Sequence-number alias across 2^32.** Rows are keyed by the `uint32`
  sequence. A new probe reuses an id while the old row is open only if at
  least 2^32 sends happen during one row's life. A row lives at most `-t`
  seconds and `-t` is at most 255, so the state is unreachable while the
  send rate stays under 2^32/255 ≈ 1.7×10^7 packets/s for that whole
  window. `TwampWrap.cfg` (`Bound = 2`, modulus 2) holds: the colliding
  send is disabled while the row is open. `TwampWrap_Unbounded.cfg`
  (`Bound = 3`) fails. The bound is what makes the state unreachable. A
  userspace `sendmsg` loop does not sustain that rate.
- **Loss and sample counters in the default mode.** Format `legacy` is the
  default, and `--print-lost-packets` is off, so `main` does not start the
  collator
  ([main_client.cpp:139](https://github.com/getCUJO/twamp-light/blob/fcda9cb58eb9d63a229b62f2e81df54e1bc4a116/src/client/main_client.cpp#L139)).
  `printStats` is also skipped unless the format is not legacy
  ([main_client.cpp:145](https://github.com/getCUJO/twamp-light/blob/fcda9cb58eb9d63a229b62f2e81df54e1bc4a116/src/client/main_client.cpp#L145)).
  `TwampLegacy.cfg` holds: after a timeout, `losses`, `samples`, lost-packet
  lines and clockcorrected rows are all still 0. The help text says `-t` is
  how long to wait "before concluding the packet is lost". In the default
  mode that conclusion is not recorded. `TimeoutRecordsLoss` fails.
  `print_lost_packet` has no caller; the call is commented out
  ([Client.cpp:839](https://github.com/getCUJO/twamp-light/blob/fcda9cb58eb9d63a229b62f2e81df54e1bc4a116/src/client/Client.cpp#L839)).
  Format `clockcorrected` prints a header
  ([Client.cpp:718](https://github.com/getCUJO/twamp-light/blob/fcda9cb58eb9d63a229b62f2e81df54e1bc4a116/src/client/Client.cpp#L718))
  and nothing writes a row. The collator does run for that format, so the
  digest can still move; the rows cannot.
- **S = 0 in the error estimate.** Every reflected packet is built with
  `0x8001`
  ([Server.cpp:17](https://github.com/getCUJO/twamp-light/blob/fcda9cb58eb9d63a229b62f2e81df54e1bc4a116/src/server/Server.cpp#L17)).
  `SBitAlwaysSet` holds. RFC 4656 §4.1.2 uses the high bit for "synchronised
  to UTC". The server has no path that clears it, including when the
  client's own Sync column would say `N`. `last_received_packet_id` is
  stored
  ([Client.cpp:627](https://github.com/getCUJO/twamp-light/blob/fcda9cb58eb9d63a229b62f2e81df54e1bc4a116/src/client/Client.cpp#L627))
  and never read. It does not affect control.
- **A complete row taking the loss branch.** Expire is enabled only for an
  incomplete row. In the fixed model a probe that was answered has a reply
  and a recorded send (`AnsweredHasReply`). The receiver stopping before the
  sender finishes is unreachable (`StopAfterSend`).
- **Reclassifying a real RTT at the default timeout.** For `-t 10`, every
  RTT the collator accepts is ≤ 10, and 10 is not greater than 15, so
  `NotReclassified` holds. The library threshold bites a genuine RTT only
  when `-t` is raised past 15, and it bites a wrapped difference at any `-t`.

## Timing conditions

The condition is the part that decides whether the state is reached. The
probability is what that condition is worth under an illustrative law. The
laws are not fits. The tight one is in the neighbourhood of the ethernet
summary in the twamp-light README (median RTT about 149 ms, sub-millisecond
spread): 74 ms each way, 1 ms at the reflector, exponential jitter of mean
0.5 ms on each leg. The wide one is in the neighbourhood of the README's
wifi summary (minimum about 153 ms, median about 159 ms, p99 about 190 ms):
70 ms floor each way, exponential jitter of mean about 11 ms, 1 ms at the
reflector. A third variant puts an illustrative 1% loss on each leg. The
engine's Monte Carlo (`-traces 8000 -seed 1` in the script, and smaller
samples while writing this note) stayed within 0.03 of the analytic CDF on
these grids.

`P(delivered and later than T)` is `P(reach) − CDF(T)`. It is the mass that
completes and misses the deadline. That is the late-reply trigger when the
session is still reading. It is not `P(not reached by T)`, which also
contains probes that are never delivered. A lost probe does not open a
ghost row. There is no reply to arrive late.

| Law | Median | p90 | p99 | P(delivered, RTT > 200 ms) | P(delivered, RTT > 250 ms) | P(delivered, RTT > 500 ms) |
|---|---:|---:|---:|---:|---:|---:|
| Tight, no loss | 151 ms | 152 | 153 | 0 | 0 | 0 |
| Wide, no loss | 161 ms | 185 | 216 | 0.0324 | 0.0006 | 0 |
| Wide, 1% each way | 161 ms | 188 | (success mass 0.9801, so p99 is not reached) | 0.0318 | 0.0006 | 0 |

On the wide law with loss, `P(never) = 0.0199`, which is `1 − 0.99²`. At
200 ms, `P(not reached) = 0.0517` splits into that 0.0199, which is a single
honest loss, and 0.0318, which is a delivered probe that will be counted
twice if the collator is still running. The tight law puts essentially all
of its mass in a 4 ms band above 149 ms, so any timeout of 160 ms or more
has trigger probability 0 at a 1 ms grid. The default `-t` is 10 s. On both
laws the mass above 1 s is below that grid. A long timeout does not cause
these bugs, and it does not hide the ones that are not about RTT.

`P(a second independent copy arrives more than 1 ms after the first)`,
conditional on both draws landing on the grid, is 0.039 on the tight law
and 0.466 on the wide law. 1 ms is a stand-in for the time from folding the
first reply to popping the row, which is a collator iteration, not a path
delay. On the wide law a duplicate is about as likely to be the later copy
as the earlier one, so the ghost-after-success form of finding 1 is common
given that a duplicate happened. The steal in finding 2 does not need that
1 ms gap. It needs the duplicate to be read, after sending has finished,
before the other probe's reply.

Per finding:

1. **Second loss.** `RTT > T + q`, where `q ≥ 0` is the delay from `sendmsg`
   to folding `CLIENT_SEND`, and the reply is read before the collator
   exits. The collator exits only when the deque is empty and sending has
   finished, so during a session that is still sending this is just
   `RTT > T + q`. The receiver's own grace after the last send is not `T`.
   `time(nullptr)` is whole seconds, and the loop continues while
   `time() - sending_completed < T`, so the grace is some value in
   `(T − 1, T]` seconds. The collator uses nanoseconds and a strict `>`.
   For a one-packet session those two deadlines are close, and the
   one-second truncation can make the receiver leave before the late reply
   is read, in which case there is a single loss and no ghost. The
   four-probe run is the case the condition describes, and it double-counted.
2. **Stolen probe.** After `sending_completed` is set, the next
   `sent_packets` datagrams that `recvmsg` returns must include every probe.
   A duplicate in that prefix displaces one probe. The displaced reply can
   arrive at any later time, including inside `-t`. The repro's reply was
   1.5 s into a 3 s timeout.
3. **Digest loss of a received probe.** `server_receive < client_send` or
   `client_receive < server_send`, as unsigned nanoseconds. That is a clock
   offset larger than the true delay of that leg, or a backward step larger
   than the time between the two stamps. One NTP second was enough, because
   the wrap is far above 15 s. Separately, a real RTT in `(15 s, -t]` when
   `-t > 15`.
4. **Shared row.** Two or more targets. No delay condition. A second reply
   that arrives after the pop also reaches finding 1.
5. **Dropped 1473-byte payload.** The length. No delay condition.
6. **Missed CLIENT_SEND.** The sender's first sleep finishes before
   `collator_started` is stored, or the load of that flag still sees 0.
   For an exponential sleep of mean 200 ms (the default), an illustrative
   collator start of 1 ms gives probability 0.0050, and 5 ms gives 0.0247
   (`TwampStartup.cfg`; median of that sleep is 139 ms). A constant delay
   larger than the start-up makes the same event unreachable. Ten runs with
   a zero delay on this host did not hit it.
7. **Wrapped JSON duration.** No receive timestamp was ever stored.
8. **SENT column.** The line is printed before the collator updates the
   statistic, which is the usual schedule, not a path delay.
9. **Sample and loss on one row.** The row is already older than `-t`, and
   the collator is scheduled between the second and third `enqueue` of a
   single reply. The network condition is the same as finding 1. The extra
   condition is that scheduling window, which is not a path delay and is
   not given a probability here.

## What to change

In the client, not in this repository:

- After a row is popped, remember the id and ignore later observations for
  it. A probe then contributes one record.
- Do not let a duplicate increment the count that stops the receiver. Stop
  on a timeout, or on one reply per sent sequence.
- Compute the digest RTT from the client clock only. If a one-way difference
  is negative, leave that series empty and say the clocks are not
  comparable. Pass `-t` into the qoo threshold, or remove the second
  threshold.
- Set `collator_started` before starting the sender, and make the flag
  atomic. The observation-list mutex does not cover it.
- Key rows by target as well as sequence, or use a sequence space per target.
- Size the server buffer to the largest payload the client sends, and do
  not advertise 1473 if 1472 is the cut. Match `sender_seq_number` in the
  client so a stateful peer still correlates.
- If no reply was received, do not subtract the receive timestamp in
  `JsonLog`.
- Either record losses in the default format or say in the help text that
  the totals require the collator. Delete `print_lost_packet` or call it.
  Emit clockcorrected rows or drop the format. Point the SENT column at
  `sent_packets`.

A longer timeout is the right answer only for finding 1, and only as a
statement about a particular path: on the wide illustrative law, 250 ms
already leaves a delivered-late probability of 0.0006, and 500 ms leaves
none that this grid can see. Findings 2 through 5 do not move with the
timeout.

## Limits, and what ΔQ could not say directly

The model is two probes, at most one extra copy, one target except in the
small multi-target spec, and no reordering buffer beyond "the reply is read
when the receiver is still in its loop". The partial-reply race is a
separate one-probe spec because the three enqueues are the only state it
needs. Liveness is weak fairness on the actions that classify and finish,
for the fixed session only. The unchecked C++ includes the socket API, the
t-digest numerics, and every payload other than the 1472/1473 boundary.

ΔQ was the right tool for the delay of a single probe and the wrong shape
for a race between two actions. Enabled actions are a weighted mixture, so
"reply and timeout, whichever finishes first, and take that successor"
cannot be two actions. The late-reply question is the CDF of one `seq(...)`
at the deadline, which is exactly `P(delivered and RTT > T)`. That was
enough, because the ghost row is a TLC state and the deadline only decides
whether the trace is timed. Two things the annotations do not express:

- A comparison of two independent draws, `P(D2 > D1 + d)`. `run.py` computes
  it from the PMF. `-traces` is what checks the PMF against the analytic CDF.
- A deadline of 10 s on a 1 ms grid. The grid stops at 8192 points
  (`MAX_BINS` in `src/deltaq/mod.rs`). It does not matter for these laws:
  the mass above 1 s is smaller than one bin. A path with a tail out at
  several seconds would need a coarser `dt` or a larger cap.

No change to the engine was required to get the numbers above.

## Prior work

The defects are in this implementation's accounting. The protocol behaviour
around them is already specified, and the places that look surprising are
mostly the specification.

- RFC 5357 §4.2.1 defines the test packet. The reflector's own sequence
  steps by one and is independent of the sender's. The Sender Sequence
  Number is a copy. The reflector responds to each test packet. The
  unauthenticated header is 41 bytes plus padding.
- RFC 5357 Appendix I is TWAMP Light. A reflector with no session state
  must copy the sender's sequence into the reflected Sequence Number. That
  is what this server does.
- RFC 8762 §1 says TWAMP Light was not specified tightly enough to
  interoperate, which is why STAMP exists. §4 defines stateless mode (copy
  the sequence; only round-trip loss is observable) and stateful mode (a
  per-session counter; each direction's loss is visible). The comment in
  `aggregateRawData` that a loss cannot be placed on one leg is that
  stateless-mode fact. Counting the same loss on all four series is this
  program's choice, and it is wrong when the row is incomplete for a reason
  other than loss.
- RFC 4656 §4.1.2 is the error-estimate field. The high bit means the clock
  is synchronised to UTC. This server always sets it.
- RFC 2680 and RFC 7679 define one-way loss and one-way delay with a waiting
  time. A packet that arrives after the wait is lost, and the delay sample
  is conditional on arriving in time. That truncation is the metric, not a
  discovery. A second loss record for the same late packet is not part of
  the metric. RFC 2681 is the round-trip delay metric; the client RTT, taken
  from the client clock alone, is the quantity that matches it.
