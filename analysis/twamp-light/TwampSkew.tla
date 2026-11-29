---- MODULE TwampSkew ----
(* One-way delays in aggregateRawData are uint64 subtractions of the two
   hosts' timestamps:

     forward = server_receive - client_send
     backward = client_receive - server_send

   sqa_stats_add_sample counts any delay strictly above 15 seconds as a
   loss (qoo-c DEFAULT_LOSS_TIMEOUT) and does not put it in the latency
   digest. A negative mathematical difference wraps to about 2^64 ns,
   which is far above 15 seconds, so the digest records a loss for a
   probe that arrived.

   The legacy printer uses a signed subtraction for the one-way columns
   and the client's own clock for RTT, so the same timestamps print a
   negative one-way delay and a sane RTT. The digest does not.

   Clocks here are small integers. "Behind" means the server stamp is
   below the client send stamp, i.e. the offset exceeds the forward delay.
   Threshold is the 15 second cut, represented as "any wrapped value". *)

EXTENDS Naturals

CONSTANT Offset
ASSUME Offset \in BOOLEAN

VARIABLES phase, cSend, cRecv, sRecv, sSend

vars == <<phase, cSend, cRecv, sRecv, sSend>>

\* Equal clocks, or the server already behind by more than the forward
\* delay. No step is required during the probe.
Init ==
  /\ phase = "init"
  /\ cSend = 0 /\ cRecv = 0 /\ sRecv = 0 /\ sSend = 0

ClientSend ==
  /\ phase = "init"
  /\ cSend' = 2
  /\ phase' = "sent"
  /\ UNCHANGED <<cRecv, sRecv, sSend>>

\* craftReflectorPacket stamps both server times from the server clock.
Reflect ==
  /\ phase = "sent"
  /\ sRecv' = IF Offset THEN 0 ELSE 2
  /\ sSend' = IF Offset THEN 0 ELSE 2
  /\ phase' = "reflected"
  /\ UNCHANGED <<cSend, cRecv>>

ClientRecv ==
  /\ phase = "reflected"
  /\ cRecv' = 3
  /\ phase' = "got"
  /\ UNCHANGED <<cSend, sRecv, sSend>>

Next == ClientSend \/ Reflect \/ ClientRecv
Spec == Init /\ [][Next]_vars

\* Unsigned forward difference wrapped, so add_sample will count a loss.
FwdWrapped == phase = "got" /\ sRecv < cSend
DigestCountsLoss == ~FwdWrapped

TypeOK ==
  /\ phase \in {"init", "sent", "reflected", "got"}
  /\ cSend \in {0, 2} /\ cRecv \in {0, 3}
  /\ sRecv \in {0, 2} /\ sSend \in {0, 2}
====
