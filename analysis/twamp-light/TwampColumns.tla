---- MODULE TwampColumns ----
(* printMetrics, with --print-lost-packets, appends two columns headed
   SENT and LOST. populateMetricData fills them from

     stats->number_of_samples
     stats->number_of_lost_packets

   of the forward-delay statistic, not from sent_packets. number_of_samples
   counts digest records (latency samples and losses), and the receiver
   prints the line before the collator has usually updated the statistic. *)

EXTENDS Naturals

VARIABLES phase, sentPackets, fwdSamples, columnSent

vars == <<phase, sentPackets, fwdSamples, columnSent>>

Init == phase = "start" /\ sentPackets = 0 /\ fwdSamples = 0 /\ columnSent = 0

Send ==
  /\ phase = "start" /\ sentPackets' = 1 /\ phase' = "sent"
  /\ UNCHANGED <<fwdSamples, columnSent>>

\* The collator has not aggregated yet. The receiver prints anyway.
PrintEarly ==
  /\ phase = "sent"
  /\ columnSent' = fwdSamples
  /\ phase' = "printed"
  /\ UNCHANGED <<sentPackets, fwdSamples>>

Next == Send \/ PrintEarly
Spec == Init /\ [][Next]_vars

\* The column headed SENT is the number of packets sent.
SentColumnHonest == phase = "printed" => columnSent = sentPackets
====
