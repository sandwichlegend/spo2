# SpO2

SpO2 shows what a computer is doing now, what it did earlier, and what a command costs to run.

## Language

**Server**:
The part of SpO2 that monitors the computer it runs on and keeps that computer's **History**.
_Avoid_: Host, agent, daemon, collector, remote

**Client**:
The part of SpO2 that a person or agent is using. It asks one or more **Servers**, including the one on its own computer, and keeps nothing they send.
_Avoid_: Viewer, controller

**History**:
A **Server**'s record of its own computer's past readings. Only that **Server** keeps it.
_Avoid_: Log, archive

**Pairing**:
Letting one **Client** connect to a **Server** without SSH, by giving it a **Pairing code** once. The **Server** remembers that **Client** until someone removes it.
_Avoid_: Login, enrolling, registering

**Pairing code**:
A line that a **Server** makes for one **Pairing**. It works once, for ten minutes, for whoever has it, unless it was made for one **Client**.
_Avoid_: Password, token, invite

**Direct**:
Said of a connection between a paired **Client** and a **Server** that doesn't go through SSH.
_Avoid_: Native, peer-to-peer

**Marker**:
The label, icon and optional color that tell one **Server**'s readings from another's.
_Avoid_: Badge, tag

**Quiet**:
Said of a menu bar item that stays hidden until its reading needs attention, or its **Server** can't be reached.
_Avoid_: Hidden, muted
