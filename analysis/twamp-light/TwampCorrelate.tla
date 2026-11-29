---- MODULE TwampCorrelate ----
(* Where the client files a reply.

   handleReflectorPacket takes the correlation id from
   ReflectorPacket.seq_number, not from sender_seq_number.
   With this repository's reflector those two fields are equal, so the
   id is the probe. With a stateful reflector (RFC 5357 §4.2.1, RFC 8762
   stateful mode) seq_number is the reflector's own counter, and the
   field that carries the probe id is sender_seq_number.

   Probes 0 and 1 have already been sent and their CLIENT_SEND rows exist.
   Arrive(p) is the reflector emitting a reply for probe p. The client's
   row key is the reflector sequence, which is p in copy mode and the
   number of reflections so far in counter mode. *)

EXTENDS Naturals

CONSTANT Mode
ASSUME Mode \in {"copy", "counter"}

Probes == {0, 1}

VARIABLES arrived, reflected, who

vars == <<arrived, reflected, who>>

\* who[id] = 0 means no reply filed there. Otherwise it is the probe id plus one,
\* so the value stays a number (0, 1 or 2) and does not mix with a string.
Init ==
  /\ arrived = [p \in Probes |-> FALSE]
  /\ reflected = 0
  /\ who = [id \in Probes |-> 0]

Arrive(p) ==
  /\ ~arrived[p]
  /\ LET rid == IF Mode = "copy" THEN p ELSE reflected
     IN who' = [who EXCEPT ![rid] = p + 1]
  /\ arrived' = [arrived EXCEPT ![p] = TRUE]
  /\ reflected' = reflected + 1

Next == \E p \in Probes : Arrive(p)
Spec == Init /\ [][Next]_vars

\* The row a reply was filed in is the probe that sent it.
Matched ==
  \A id \in Probes : who[id] = 0 \/ who[id] = id + 1

TypeOK ==
  /\ arrived \in [Probes -> BOOLEAN]
  /\ reflected \in 0..2
  /\ who \in [Probes -> 0..2]
====
