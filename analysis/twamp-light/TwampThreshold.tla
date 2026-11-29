---- MODULE TwampThreshold ----
(* Two timeouts that the code does not connect.

   The collator and the receiver use -t (uint8 seconds, default 10).
   sqa_stats_add_sample uses a fixed 15 second threshold and, above it,
   increments the loss counter instead of the latency distribution.
   Nothing in the client copies -t into that threshold.

   A reply the collator has accepted (its wall age is within -t, and the
   row is complete) is then passed to add_sample. If its timestamp RTT is
   in (15, ClientTimeout], the digest records it as a loss. *)

EXTENDS Naturals

CONSTANT ClientTimeout
ASSUME ClientTimeout \in 0..255

StatsThreshold == 15

VARIABLE phase, rtt, recordedLoss

vars == <<phase, rtt, recordedLoss>>

Init == phase = "wait" /\ rtt = 0 /\ recordedLoss = FALSE

\* d is an RTT in whole seconds that the collator still accepts.
Accept(d) ==
  /\ phase = "wait"
  /\ d \in 0..ClientTimeout
  /\ rtt' = d
  /\ phase' = "accepted"
  /\ recordedLoss' = (d > StatsThreshold)

Next == \E d \in 0..ClientTimeout : Accept(d)
Spec == Init /\ [][Next]_vars

NotReclassified == phase = "accepted" => ~recordedLoss

TypeOK == phase \in {"wait", "accepted"} /\ rtt \in 0..255 /\ recordedLoss \in BOOLEAN
====
