---- MODULE TwampJson ----
(* JsonLog sets

     duration_nanoseconds =
       last_packet_received_epoch_nanoseconds
         - first_packet_sent_epoch_nanoseconds

   both uint64. last_packet_received stays 0 when no reply was ever
   stamped. The subtraction wraps. *)

EXTENDS Naturals

VARIABLE phase

vars == <<phase>>

Init == phase = "sent"

\* No reply arrived. first send is a positive timestamp, last receive is 0.
Log == phase = "sent" /\ phase' = "logged"

Next == Log
Spec == Init /\ [][Next]_vars

firstSend == 1
lastRecv == 0

\* lastRecv < firstSend is the case the uint64 subtraction wraps.
DurationSane == phase = "logged" => lastRecv >= firstSend
====
