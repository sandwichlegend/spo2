# SpO2

SpO2 shows what a computer is doing now, what it did earlier, and what a command costs to run.

## Language

**Server**:
The part of SpO2 that monitors the computer it runs on and keeps that computer's **History**.
_Avoid_: Host, agent, daemon, collector, remote

**Client**:
The part of SpO2 that a person or agent is using. It asks one or more **Servers**, including the one on its own computer, and keeps nothing they send.
_Avoid_: Viewer, controller

**Pairing**:
Letting one **Client** read a **Server** without SSH, by giving it a one-time code. The **Server** remembers that **Client** until someone removes it.
_Avoid_: Login, enrolling, registering

**History**:
A **Server**'s record of its own computer's past readings. Only that **Server** keeps it.
_Avoid_: Log, archive

**Marker**:
The label, icon and optional color that tell one **Server**'s readings from another's.
_Avoid_: Badge, tag

**Quiet**:
Said of a menu bar item that stays hidden until its reading crosses a threshold, which the user can change, or its **Server** can't be reached.
_Avoid_: Hidden, muted
