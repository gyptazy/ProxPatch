# Architecture

ProxPatch runs as a systemd service on **one** node of a Proxmox VE cluster. All cluster operations go through the Proxmox API via the local `pvesh` binary; requests for other nodes are proxied by Proxmox itself. SSH is only used where the API has no equivalent: running `apt-get dist-upgrade` and checking whether a node needs a reboot.

## Modules

| Module           | Responsibility                                                               |
| ---------------- | ---------------------------------------------------------------------------- |
| `workflow.rs`    | The rolling patch workflow, rollback and recovery                            |
| `pve.rs`         | `pvesh` wrapper, waiting for worker tasks (UPIDs)                            |
| `cluster.rs`     | Node and guest discovery, quorum and health checks, maintenance status      |
| `updates.rs`     | Package index refresh, pending updates, `dist-upgrade`, reboot detection    |
| `maintenance.rs` | Enabling/disabling node maintenance mode                                     |
| `evacuate.rs`    | Migration planning for non-HA guests, migrations, waiting for an empty node |
| `ceph.rs`        | PG health check and `noout` flag                                             |
| `proxlb.rs`      | Stopping/starting ProxLB                                                     |
| `state.rs`       | Persistent progress to finish interrupted work                               |
| `ssh.rs`         | Remote command execution                                                     |

## Execution Flow

```mermaid
flowchart TD
    A([Start cycle]) --> R[Finish unfinished work<br/>from state file]
    R --> B[Discover nodes via pvesh<br/>local node last]
    B --> C{Next node}
    C --> D[Refresh apt index & list updates via API]
    D --> E[dist-upgrade via SSH]
    E --> F{Reboot required?}
    F -- No --> C
    F -- Yes --> G{Preflight:<br/>quorum, all nodes online,<br/>guests fit, Ceph clean}
    G -- No --> C
    G -- Yes --> H[Enable maintenance mode]
    H --> I[Migrate non-HA guests]
    I --> J[Wait until node is empty]
    J --> K[Set Ceph noout, reboot via API]
    K --> L[Wait for node to rejoin]
    L --> M[Unset noout, disable maintenance,<br/>migrate guests back]
    M --> C
    C -- Done --> Z[Sleep interval]
```

## Safety Guarantees
- Only one node is out of service at any time. A node is only taken down when the cluster is quorate, all members are online and no other node is in maintenance mode.
- No guest downtime: HA guests are moved by the HA stack, other VMs are live-migrated. Nodes that cannot be emptied are not rebooted.
- Failures before a reboot are rolled back and the node is skipped; failures after a reboot abort the cycle.
- Progress is persisted, so an interrupted run (including ProxPatch rebooting its own node) is completed on the next start before anything else happens.
- On hyper-converged clusters, Ceph must be healthy before and after every reboot; `noout` prevents rebalancing while a node is down.
