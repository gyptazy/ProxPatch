# ProxPatch - An automated rolling patch manager for Proxmox clusters
<img align="left" src="https://cdn.gyptazy.com/img/ProxPatch_github.jpg"/>

<br clear="left">

<p float="center">
  <img src="https://img.shields.io/github/license/gyptazy/ProxPatch"/>
  <img src="https://img.shields.io/github/contributors/gyptazy/ProxPatch"/>
  <img src="https://img.shields.io/github/last-commit/gyptazy/ProxPatch/main"/>
  <img src="https://img.shields.io/github/issues-raw/gyptazy/ProxPatch"/>
  <img src="https://img.shields.io/github/issues-pr/gyptazy/ProxPatch"/>
</p>

# Table of Contents

- [Overview](#overview)
- [Demo](#demo)
- [Requirements](#requirements)
- [Installation](#installation)
  - [Debian Repository](#debian-repository)
  - [Debian Packages](#debian-packages)
- [Configuration](#configuration)
- [Usage](#usage)
- [How it Works](#how-it-works)
- [Community & Support](#community--support)
- [Author](#author)
- [Disclaimer](#disclaimer)

---

**ProxPatch** (written by [gyptazy](https://gyptazy.com/proxpatch/)) is a lightweight, automation-first patch orchestration tool for Proxmox VE clusters. It performs **rolling security updates** across nodes, safely evacuates HA guests via maintenance mode, reboots when required, and keeps cluster downtime to a minimum.

The design goal is simple:
> [!TIP]
> Patch every node automatically without disrupting running workloads.

## Overview
ProxPatch is a rolling patch orchestration tool for Proxmox VE clusters that automates one of the most repetitive and risk-prone operational tasks: keeping cluster nodes updated without interrupting running workloads.

Instead of manually draining nodes, migrating VMs, applying updates, and rebooting one host at a time, ProxPatch coordinates this process automatically. It inspects the cluster state, upgrades nodes via SSH, determines whether a reboot is required, puts affected nodes into maintenance mode so that HA guests are migrated away, and performs controlled reboots while keeping the cluster operational.

The tool is intentionally minimal and transparent. It does not rely on external orchestration frameworks, databases, or API tokens. By using the Proxmox VE API through the native `pvesh` binary and SSH only for the package upgrade itself and a clear execution flow, ProxPatch remains easy to audit, predictable in behavior, and suitable for both homelabs and production environments. The initial idea was to implement this into my already exisiting [ProxLB](https://github.com/gyptazy/ProxLB) project which handles DRS alike load balancing of VMs across Proxmox clusters. However, missing API endpoints for patching and rebooting nodes in a rolling fashion made it necessary to implement this as a separate tool (or to always patch the Proxmox API which could lead into additional issues in long-term).

At its core, ProxPatch follows a simple philosophy:

- Prefer safety over speed  
- Avoid unnecessary downtime  
- Keep the cluster running at all times  
- Make automation observable and debuggable  
- Stay lightweight and dependency-free  
- Play together with [ProxLB](https://github.com/gyptazy/ProxLB)

ProxPatch is not a full lifecycle manager or HA replacement. Instead, it focuses on one job and does it well: **unattended and fully automated rolling patching of Proxmox nodes with minimal service disruption**.

## ProxPatch Demo
<img src="https://cdn.gyptazy.com/img/ProxPatch_demo.gif"/>

*Note*: You can find this in better quality at [YouTube](https://www.youtube.com/watch?v=pdlf3xWHKrQ&lc).

## Requirements
ProxPatch is designed to run inside a Proxmox VE cluster and relies only on native tooling already present on every installation.

> [!IMPORTANT]
> ProxPatch requires at least **Proxmox VE 9.3** (9.3.1 or newer) on **all** cluster nodes. If any node runs an older version, ProxPatch logs an error and does not patch the cluster.

* Proxmox VE cluster with **Proxmox VE 9.3 or newer** on every node
    * Minimum of three Nodes
    * Cluster must be quorate and all nodes must be online
    * Shared storage (e.g. Ceph, NFS) for live migration
    * Guests that must keep running during a reboot have to be **HA-managed**
* Root SSH access from the ProxPatch node to all cluster nodes (the cluster's own root SSH trust works out of the box)
* Optionally: [ProxLB](https://github.com/gyptazy/ProxLB)

## Installation
To quickly get started with ProxPatch, you can install it directly from the official Debian repository. This is the recommended method for most users as it ensures you receive updates and security patches automatically.

> [!CAUTION]
> ProxPatch must run on exactly one node per cluster.
Do not enable or start the proxpatch service on multiple nodes simultaneously.

### Debian Repository

```
# Add the official gyptazy.com repository
curl https://git.gyptazy.com/api/packages/gyptazy/debian/repository.key -o /etc/apt/keyrings/gyptazy.asc
echo "deb [signed-by=/etc/apt/keyrings/gyptazy.asc] https://packages.gyptazy.com/api/packages/gyptazy/debian trixie main" | sudo tee -a /etc/apt/sources.list.d/gyptazy.list
apt-get update

# Install ProxPatch
apt-get install -y proxpatch
```

### Debian Packages

You can also download and install the latest Debian package directly from the gyptazy CDN:

* https://cdn.gyptazy.com/debian/proxpatch/

## Configuration
ProxPatch is designed to work out of the box with minimal setup. In most environments, **no configuration is required**.

However, if you need to customize ProxPatch's behavior, you can create a configuration file at `/etc/proxpatch/proxpatch.yaml`, which is loaded automatically. This file allows you to adjust several settings. Please see the [configuration documentation](https://github.com/gyptazy/ProxPatch/tree/main/docs) for detailed information on available options and their effects.

## Usage
ProxPatch is designed to run fully automated rolling updates across your Proxmox VE cluster. To begin the rolling upgrade process, simply enable and start the provided systemd unit:

```bash
systemctl enable proxpatch
systemctl start proxpatch
```

The service patches the cluster right after starting and then repeats every `sleep_wait_time` (default: 12 hours).

To patch the cluster immediately from the command line, run a single patch cycle in the foreground:

```bash
proxpatch --patch-now
```

The process exits when the cycle is done (exit code `0` on success, `1` on failure). To see what ProxPatch would do without changing anything, combine it with a dry-run:

```bash
proxpatch --patch-now --dry-run
```

| Option            | Description                                                                  |
| ----------------- | ---------------------------------------------------------------------------- |
| `-c`, `--config`  | Custom configuration file path (default: `/etc/proxpatch/proxpatch.yaml`)    |
| `--patch-now`     | Run a single patch cycle immediately and exit (alias: `--once`)              |
| `--dry-run`       | Only show pending updates and reboot decisions; no changes are made          |
| `-d`, `--debug`   | Enable debug logging                                                         |

ProxPatch logs to syslog and to stderr (`journalctl -u proxpatch` when running as a service).

## How it Works

ProxPatch runs on one node of the cluster and talks to the Proxmox VE API through the local `pvesh` binary. Requests for other nodes are proxied by Proxmox itself, so no API tokens are needed. SSH (`root@<node-ip>`) is only used for the one thing the API cannot do: running `apt-get -y dist-upgrade`.

### Cluster Checks
At the start of every cycle, ProxPatch:

1. **Discovers the nodes** – `pvesh get /cluster/status` provides the names, IPs and online state of all nodes.
2. **Checks the cluster health** – the cluster must be quorate and no node may be offline. Otherwise the cycle is aborted. With `ignore_all_nodes_online: True`, offline nodes are skipped instead, as long as the cluster stays quorate with one more node down.
3. **Checks the versions** – `pvesh get /nodes/{node}/version` is queried for every node. If any node is below Proxmox VE 9.3.1, an error is logged and the cycle is aborted before anything is changed.

Nodes are then processed one after another. The node ProxPatch runs on always goes **last**, because it reboots itself.

### Per Node

1. **Health check** – the cluster must still be quorate with all nodes online.
2. **Check for updates** – `pvesh create /nodes/{node}/apt/update` refreshes the package index, `pvesh get /nodes/{node}/apt/update` lists pending updates. Nodes without updates are skipped.
3. **Reboot required?** – A reboot is required when a kernel (`proxmox-kernel-*`, `pve-kernel-*`, `linux-image-*`, `proxmox-default-kernel`) or glibc (`libc6`, `libc-bin`) update is pending.
4. **Upgrade** – `apt-get -y dist-upgrade` via `ssh root@<node-ip>` (non-interactive, keeping existing config files). ProxPatch waits until the upgrade has finished.
5. **Maintenance mode** – only if a reboot is required: `pvesh set /nodes/{node}/maintenance --maintenance-mode enable`. The HA stack moves all HA-managed guests away.
6. **Ceph OSDs** – all OSDs of the node (`pvesh get /nodes/{node}/ceph/osd`) are marked out via `pvesh create /nodes/{node}/ceph/osd/{id}/out`. Without Ceph, or with `ceph_support: False` in the config, this step is skipped.
7. **Evacuate** – ProxPatch waits until no running HA guest is left on the node, for at most `migration_wait_time` (default: 1 hour). Running guests that are not HA-managed are **not** migrated; they are listed as a warning and will be affected by the reboot.
8. **Reboot** – `pvesh create /nodes/{node}/status --command reboot`.
9. **Wait** – until the node went offline and is back online in `/cluster/status`, for at most one hour.
10. **Back into service** – `pvesh set /nodes/{node}/maintenance --maintenance-mode disable` and all OSDs are marked in again via `pvesh create /nodes/{node}/ceph/osd/{id}/in`.

After all nodes are done, ProxPatch sleeps for `sleep_wait_time` (default: 12 hours) and starts the next cycle.

### Safety

* Only one node is taken out of service at a time, and only while the cluster is quorate and all nodes are online.
* Any failure aborts the whole cycle, so no further node is touched. The next attempt happens after `sleep_wait_time`.
* If HA guests are not migrated within `migration_wait_time`, the node is **not** rebooted: maintenance mode is disabled and the OSDs are marked in again.
* If a node does not come back online within one hour, a syslog error is logged and the node stays in maintenance mode for manual inspection.
* The node in maintenance is stored in `/var/lib/proxpatch/state.json`. When ProxPatch reboots its own node, or is interrupted otherwise, the next cycle first disables maintenance mode and marks the OSDs in again before anything else happens.

### Flow Diagram

```mermaid
flowchart TD
    A([Start cycle]) --> R{Unfinished maintenance<br/>in state file?}
    R -- Yes --> R1[Wait for node online,<br/>disable maintenance, OSDs in]
    R1 --> B
    R -- No --> B[API: cluster status<br/>names, IPs, online state]
    B --> Q{Quorate &<br/>all nodes online?}
    Q -- No --> ABORT[Log error<br/>abort cycle]
    Q -- Yes --> V[API: version of every node]
    V --> VC{All nodes on<br/>PVE 9.3.1 or newer?}
    VC -- No --> ABORT
    VC -- Yes --> C{Next node<br/>local node last}

    C --> D[API: refresh apt index &<br/>list pending updates]
    D --> U{Updates<br/>available?}
    U -- No --> C
    U -- Yes --> E[SSH root@IP:<br/>apt-get -y dist-upgrade]
    E --> F{Kernel or glibc<br/>update?}
    F -- No --> C
    F -- Yes --> H[API: enable maintenance mode<br/>API: mark Ceph OSDs out]
    H --> J{HA guests migrated within<br/>migration_wait_time?}
    J -- No --> RB[Disable maintenance<br/>mark OSDs in] --> ABORT
    J -- Yes --> K[API: reboot node]
    K --> L{Node back online<br/>within 1 hour?}
    L -- No --> ABORT2[Syslog error, abort cycle<br/>node stays in maintenance]
    L -- Yes --> M[API: disable maintenance mode<br/>API: mark Ceph OSDs in]
    M --> C

    C -- All nodes done --> Z[Sleep sleep_wait_time<br/>default 12 hours]
    ABORT --> Z
    ABORT2 --> Z
    Z --> A
```

## Community & Support

Have questions, ideas, or need help with ProxPatch?  
There are multiple ways to get support and connect with the community.

[Join the ProxPatch Discord server](https://discord.gg/p9UxdMnx) for real-time discussions, help, and exchange with other users.

If you found a bug, want to request a feature, or suggest an improvement, please [create](https://github.com/gyptazy/ProxPatch/issues) an issue on GitHub. Your feedback is invaluable in making ProxPatch better for everyone!

## Author
* [Florian Paul Azim Hoberg (gyptazy)](https://gyptazy.com/proxpatch/)
* [proxpatch.de](https://proxpatch.de)

## Disclaimer
This software is provided “as is”, without warranty of any kind. Use it at your own risk. The authors and contributors are not liable for any damages resulting from its use. This project is in an early development stage and should be considered experimental. It is provided as-is and may contain bugs, incomplete features, or unexpected behavior.
Do not use this software in production environments without thorough testing. You are strongly advised to evaluate and validate all functionality in isolated test labs or staging environments before deploying it anywhere else.
The authors and contributors accept no responsibility or liability for any data loss, downtime, damage, or other issues that may arise from the use or misuse of this project. By using this software, you acknowledge that you do so entirely at your own risk.
