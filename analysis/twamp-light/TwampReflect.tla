---- MODULE TwampReflect ----
(* Session-Reflector sequence numbers.

   RFC 5357 §4.2.1: the reflector's own Sequence Number is independent of
   the sender's and steps by one. Appendix I, for a reflector that has no
   session state: it MUST copy the sender's Sequence Number into that
   field. RFC 8762 §4 restates the split as STAMP stateless versus stateful.

   Mode = "copy" is Server::craftReflectorPacket: both sequence fields are
   the sender's sequence. Mode = "counter" is the stateful rule. There is
   no set of sequences already reflected, so the same sender sequence can
   be emitted twice. That is what stateless means. *)

EXTENDS Sequences, Naturals

CONSTANT Mode
ASSUME Mode \in {"copy", "counter"}

Seqs == {0, 1}

VARIABLES arrivals, out, senderOut, counter

vars == <<arrivals, out, senderOut, counter>>

Init ==
  /\ arrivals = [s \in Seqs |-> 0]
  /\ out = <<>> /\ senderOut = <<>>
  /\ counter = 0

\* One arrival of sender sequence s. A second arrival is a duplicate on
\* the wire. craftReflectorPacket does not consult any per-session table.
Arrive(s) ==
  /\ arrivals[s] < 2
  /\ arrivals' = [arrivals EXCEPT ![s] = @ + 1]
  /\ senderOut' = Append(senderOut, s)
  /\ IF Mode = "copy"
       THEN /\ out' = Append(out, s)
            /\ UNCHANGED counter
       ELSE /\ out' = Append(out, counter)
            /\ counter' = counter + 1

Next == \E s \in Seqs : Arrive(s)
Spec == Init /\ [][Next]_vars

\* Appendix I: the reflected Sequence Number equals the sender's.
Copied == \A i \in 1..Len(out) : out[i] = senderOut[i]

\* §4.2.1: an independent counter steps by one, duplicates included.
\* A stateless light reflector is not required to do this.
StepsByOne == \A i \in 2..Len(out) : out[i] = out[i - 1] + 1

\* craftReflectorPacket hardcodes the error estimate to 0x8001, whose
\* high bit is the synchronisation bit. Nothing in the server clears it,
\* so an estimate with S = 0 is not a reachable packet field.
Estimate == 32769
SBitAlwaysSet == Estimate >= 32768

TypeOK ==
  /\ arrivals \in [Seqs -> 0..2]
  /\ counter \in 0..4
  /\ Len(out) = Len(senderOut) /\ Len(out) <= 4
====
