---- MODULE TwampMulti ----
(* One sender index, two targets. sendPacket sends the same sequence
   number to every target and increments sent_packets once per successful
   sendmsg. runSenderThread enqueues one CLIENT_SEND observation, keyed by
   that index. Both replies carry the same sequence, so process_observation
   folds them into one row. The first complete reply is enough for the
   collator to pop it as a single sample. *)

EXTENDS Naturals

VARIABLES phase, sentPackets, samples, losses, overwritten

vars == <<phase, sentPackets, samples, losses, overwritten>>

Init ==
  /\ phase = "idle"
  /\ sentPackets = 0 /\ samples = 0 /\ losses = 0
  /\ overwritten = FALSE

\* runSenderThread / sendPacket, two targets, one index.
Send ==
  /\ phase = "idle"
  /\ sentPackets' = 2
  /\ phase' = "open"
  /\ UNCHANGED <<samples, losses, overwritten>>

\* A reply arrives and is folded. The second one, while the row is still
\* open, overwrites the timestamps of the first. Pop has not run yet.
Reply ==
  /\ phase = "open"
  /\ overwritten' = TRUE
  /\ UNCHANGED <<phase, sentPackets, samples, losses>>

\* check_if_oldest pops a complete row. One sample, two transmissions.
Pop ==
  /\ phase = "open"
  /\ samples' = 1
  /\ phase' = "popped"
  /\ UNCHANGED <<sentPackets, losses, overwritten>>

Finish ==
  /\ phase = "popped"
  /\ phase' = "done"
  /\ UNCHANGED <<sentPackets, samples, losses, overwritten>>

Next == Send \/ Reply \/ Pop \/ Finish
Spec == Init /\ [][Next]_vars

\* At the end, loss records plus sample records equal packets sent.
Balances == phase = "done" => samples + losses = sentPackets

\* Two targets never share a row.
NoAlias == ~overwritten

TypeOK ==
  /\ phase \in {"idle", "open", "popped", "done"}
  /\ sentPackets \in {0, 2} /\ samples \in {0, 1} /\ losses \in {0}
  /\ overwritten \in BOOLEAN
====
