---- MODULE TwampStartup ----
(* The sender sleeps an exponential inter-packet time (default mean 200 ms)
   before the first send, then reads collator_started. The collator is
   started on the main thread after the sender thread is created.

   The early-send trigger is: that sleep finishes before the collator
   sets the flag. The deadline in the configuration is an illustrative
   startup latency, not a measurement of this machine. P(sleep <= d) is
   the probability of the trigger if the collator takes d milliseconds
   to start. A constant inter-packet delay of several milliseconds makes
   the same event unreachable for any startup shorter than that delay. *)

EXTENDS Naturals

VARIABLE phase
vars == <<phase>>

Init == phase = "asleep"
Wake == phase = "asleep" /\ phase' = "sent"
Next == Wake
Spec == Init /\ [][Next]_phase

Sent == phase = "sent"
====
