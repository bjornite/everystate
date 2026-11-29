---- MODULE TwampTime ----
(* Client RTT in computeTimeData and in the legacy printer:

     rtt = client_receive_time - client_send_time

   both sides are uint64_t. If the client clock steps backward by more
   than the time between the two stamps, the subtraction wraps. The
   printed RTT is then a value near 2^64 nanoseconds, not a negative.

   Steps = FALSE is a client clock that does not go backwards between the
   two stamps. Ticks forward are allowed and cannot wrap. *)

EXTENDS Naturals

CONSTANT Steps
ASSUME Steps \in BOOLEAN

Max == 3

VARIABLES phase, clock, cSend, cRecv

vars == <<phase, clock, cSend, cRecv>>

Init == phase = "init" /\ clock = 2 /\ cSend = 0 /\ cRecv = 0

\* craftSenderPacket / get_timestamp, the client send stamp.
ClientSend ==
  /\ phase = "init"
  /\ cSend' = clock /\ phase' = "sent"
  /\ UNCHANGED <<clock, cRecv>>

\* Kernel or userspace receive stamp, the same client clock.
ClientRecv ==
  /\ phase = "sent"
  /\ cRecv' = clock /\ phase' = "got"
  /\ UNCHANGED <<clock, cSend>>

Tick ==
  /\ clock < Max /\ clock' = clock + 1
  /\ UNCHANGED <<phase, cSend, cRecv>>

\* settimeofday, an NTP step, or any CLOCK_REALTIME jump backward.
StepBack ==
  /\ Steps /\ clock > 0 /\ clock' = clock - 1
  /\ UNCHANGED <<phase, cSend, cRecv>>

Next == ClientSend \/ ClientRecv \/ Tick \/ StepBack
Spec == Init /\ [][Next]_vars

\* The code's uint64 subtraction wrapped.
Wrapped == phase = "got" /\ cRecv < cSend
NoWrappedRtt == ~Wrapped

TypeOK ==
  /\ phase \in {"init", "sent", "got"}
  /\ clock \in 0..Max /\ cSend \in 0..Max /\ cRecv \in 0..Max
====
