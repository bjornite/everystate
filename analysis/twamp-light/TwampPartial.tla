---- MODULE TwampPartial ----
(* One probe, after CLIENT_SEND has been folded. The reply is three
   observations enqueued by handleReflectorPacket, in this order:
   SERVER_SEND, SERVER_RECEIVE, CLIENT_RECEIVE. Each enqueue takes and
   releases the observation-list mutex, so the collator can run between
   them. The timeout check runs only when that queue is empty
   (runCollatorThread).

   aggregateRawData then does two things that do not agree. If client send
   and server receive are present it records a forward sample. If any of
   the four timestamps is missing it also counts a loss on every series,
   and it records an RTT sample of whatever one-way sum it has, which is
   just the forward leg when the return stamp is missing.

   Atomic = TRUE enqueues the three observations in one step, which is the
   shape the code would have if it held the lock across all three. *)

EXTENDS Sequences, Naturals

CONSTANT Atomic
ASSUME Atomic \in BOOLEAN

VARIABLES
  armed, queue, nextEnq,
  srvSend, srvRecv, cliRecv,
  open, fwdSamples, rttSamples, lossRecords

vars == <<armed, queue, nextEnq, srvSend, srvRecv, cliRecv, open,
          fwdSamples, rttSamples, lossRecords>>

Init ==
  /\ armed = FALSE /\ queue = <<>> /\ nextEnq = 0
  /\ srvSend = FALSE /\ srvRecv = FALSE /\ cliRecv = FALSE
  /\ open = TRUE
  /\ fwdSamples = 0 /\ rttSamples = 0 /\ lossRecords = 0

\* The row's age has crossed the timeout. This is a scheduling fact about
\* the collator, not a third network leg; see the report.
Arm ==
  /\ ~armed /\ armed' = TRUE
  /\ UNCHANGED <<queue, nextEnq, srvSend, srvRecv, cliRecv, open,
                 fwdSamples, rttSamples, lossRecords>>

Enqueue ==
  /\ ~Atomic /\ nextEnq < 3 /\ open
  /\ LET name == IF nextEnq = 0 THEN "srvSend"
                 ELSE IF nextEnq = 1 THEN "srvRecv"
                 ELSE "cliRecv"
     IN queue' = Append(queue, name)
  /\ nextEnq' = nextEnq + 1
  /\ UNCHANGED <<armed, srvSend, srvRecv, cliRecv, open, fwdSamples, rttSamples, lossRecords>>

EnqueueAll ==
  /\ Atomic /\ nextEnq = 0 /\ open
  /\ queue' = <<"srvSend", "srvRecv", "cliRecv">>
  /\ nextEnq' = 3
  /\ UNCHANGED <<armed, srvSend, srvRecv, cliRecv, open, fwdSamples, rttSamples, lossRecords>>

Fold ==
  /\ open /\ queue # <<>>
  /\ queue' = Tail(queue)
  /\ srvSend' = (srvSend \/ (Head(queue) = "srvSend"))
  /\ srvRecv' = (srvRecv \/ (Head(queue) = "srvRecv"))
  /\ cliRecv' = (cliRecv \/ (Head(queue) = "cliRecv"))
  /\ UNCHANGED <<armed, nextEnq, open, fwdSamples, rttSamples, lossRecords>>

\* check_if_oldest, incomplete branch, then aggregateRawData.
Expire ==
  /\ open /\ queue = <<>> /\ armed
  /\ ~(srvSend /\ srvRecv /\ cliRecv)
  /\ LET fwd == srvRecv   \* client send is already on the row
         all4 == srvSend /\ srvRecv /\ cliRecv
     IN /\ fwdSamples' = fwdSamples + IF fwd /\ ~all4 THEN 1 ELSE 0
        /\ rttSamples' = rttSamples + IF fwd /\ ~all4 THEN 1 ELSE 0
        /\ lossRecords' = lossRecords + 1
  /\ open' = FALSE
  /\ UNCHANGED <<armed, queue, nextEnq, srvSend, srvRecv, cliRecv>>

Complete ==
  /\ open /\ queue = <<>>
  /\ srvSend /\ srvRecv /\ cliRecv
  /\ open' = FALSE
  /\ rttSamples' = rttSamples + 1
  /\ UNCHANGED <<armed, queue, nextEnq, srvSend, srvRecv, cliRecv, fwdSamples, lossRecords>>

Next == Arm \/ Enqueue \/ EnqueueAll \/ Fold \/ Expire \/ Complete
Spec == Init /\ [][Next]_vars

TypeOK ==
  /\ armed \in BOOLEAN /\ open \in BOOLEAN
  /\ nextEnq \in 0..3 /\ Len(queue) <= 3
  /\ srvSend \in BOOLEAN /\ srvRecv \in BOOLEAN /\ cliRecv \in BOOLEAN
  /\ fwdSamples \in 0..1 /\ rttSamples \in 0..1 /\ lossRecords \in 0..1

\* A received probe must not contribute both a forward sample and a loss
\* on that same series. aggregateRawData does both when the row is expired
\* with server-receive present and client-receive absent.
NoFwdSampleAndLoss == ~(fwdSamples > 0 /\ lossRecords > 0)
====
