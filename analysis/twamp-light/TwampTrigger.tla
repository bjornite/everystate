---- MODULE TwampTrigger ----
(* Delay of one reflected probe, as one action, so the three legs are a
   single ΔQ (seq), not three racing actions. The engine treats enabled
   actions as a weighted mixture; a race belongs inside one annotation.

   The late-reply trigger is not a second action. It is the event
   "this delay completes, and its value exceeds the collator timeout".
   P(delivered and RTT > T) is success minus the CDF at T, read off
   DELTAQ_DEADLINE. The distribution below is illustrative. It is not a
   fit to a trace. The shape follows the ethernet summary printed in the
   twamp-light README (median RTT about 149 ms, sub-millisecond spread):
   74 ms each way, 1 ms reflector, exponential jitter of mean 0.5 ms. *)

EXTENDS Naturals

VARIABLE phase
vars == <<phase>>

Init == phase = "flight"
Arrive == phase = "flight" /\ phase' = "done"
Next == Arrive
Spec == Init /\ [][Next]_phase

Done == phase = "done"
====
