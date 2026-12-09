# Architecture

ProxPatch runs as a systemd service on **one** node of a Proxmox VE cluster. All cluster operations go through the Proxmox VE API via the local `pvesh` binary; requests for other nodes are proxied by Proxmox itself. SSH (`root@<node-ip>`) is only used where the API has no equivalent: running `apt-get -y dist-upgrade`.

ProxPatch requires at least **Proxmox VE 9.3** (9.3.1 or newer) on all cluster nodes.

## Modules

| Module        | Responsibility                                                                 |
| ------------- | ------------------------------------------------------------------------------ |
| `main.rs`     | CLI arguments, main loop and sleeping between cycles                           |
| `patch.rs`    | The rolling patch workflow, version check, evacuation, reboot and recovery     |
| `pve.rs`      | `pvesh` wrapper: cluster status, versions, apt, tasks, maintenance, reboot |
| `ssh.rs`      | `apt-get -y dist-upgrade` on a node via SSH                                     |
| `state.rs`    | Persists the node in maintenance to finish interrupted work                    |
| `config.rs`   | Optional YAML configuration                                                    |
| `logger.rs`   | Logging to syslog and stderr                                                   |

## Execution Flow

```mermaid
flowchart TD
    A([Start cycle]) --> R[Finish unfinished maintenance<br/>from state file]
    R --> B[API: cluster status<br/>names, IPs, online state]
    B --> Q{Quorate &<br/>all nodes online?}
    Q -- No --> X[Abort cycle]
    Q -- Yes --> V[API: version of every node]
    V --> VC{All nodes on<br/>PVE 9.3.1 or newer?}
    VC -- No --> X
    VC -- Yes --> C{Next node<br/>local node last}
    C --> D[API: refresh apt index & list updates]
    D --> E[SSH: apt-get -y dist-upgrade]
    E --> F{Kernel or glibc<br/>update?}
    F -- No --> C
    F -- Yes --> H[API: enable maintenance mode<br/>set Ceph noout via SSH]
    H --> J[Wait until HA guests are migrated]
    J --> K[API: reboot node]
    K --> L[Wait for node to be back online]
    L --> M[API: disable maintenance mode<br/>unset Ceph noout via SSH]
    M --> C
    C -- Done --> Z[Sleep sleep_wait_time]
    X --> Z
    Z --> A
```

## Safety Guarantees
- Only one node is out of service at any time. A node is only taken down when the cluster is quorate and all members are online.
- No cluster is patched unless every node runs Proxmox VE 9.3.1 or newer.
- Nodes are only rebooted when a kernel or glibc update was installed.
- HA guests are moved by the HA stack through maintenance mode. If they are not migrated within `migration_wait_time`, the node is not rebooted and maintenance mode is disabled again.
- Any failure aborts the cycle, so no further node is taken down. A node that does not come back online within one hour stays in maintenance mode and a syslog error is logged.
- The node in maintenance is persisted, so an interrupted run (including ProxPatch rebooting its own node) is completed on the next cycle before anything else happens.
