# Configuration
ProxPatch is designed to work out of the box with minimal setup. In most environments, **no configuration is required**.

- ProxPatch only needs to be installed on **one** Proxmox VE node per cluster.
- From that node, it automatically discovers all other nodes in the cluster and orchestrates patching, migrations, and reboots.

By default, ProxPatch uses what already exists in a standard Proxmox cluster setup:

- The local `pvesh` binary for all API calls (cluster discovery, versions, package lists, maintenance mode, reboots). No API tokens are required.
- The cluster's existing SSH keys and trust relationships to connect to other nodes as **`root`**. SSH is only used to run `apt-get -y dist-upgrade`. Host key checking is disabled for these connections.

If your cluster was created normally and all nodes run Proxmox VE 9.3 or newer, you can run ProxPatch immediately after installing it.

## Config File
ProxPatch reads `/etc/proxpatch/proxpatch.yaml` if it exists. A different file can be passed with `-c`. The file is read once at startup, so restart the service after changing it. An example is installed to `/usr/share/doc/proxpatch/examples/proxpatch.yaml`.

All keys are optional; times are given in seconds. Omitted keys use the defaults shown here:

```yaml /etc/proxpatch/proxpatch.yaml
# How long to sleep before starting the next patch cycle (default: 12 hours).
sleep_wait_time: 43200
# How long to wait for HA guests to be migrated after enabling maintenance mode (default: 1 hour).
migration_wait_time: 3600
# Set the Ceph noout flag for a node while it is in maintenance (default: True).
ceph_support: True
# Patch the cluster even if some nodes are offline (default: False).
ignore_all_nodes_online: False
```

### Guests That Are Not HA-Managed
Maintenance mode only moves HA-managed guests. ProxPatch does not migrate other guests; running non-HA guests are listed as a warning before the reboot and are affected by it. Add guests that must keep running to HA.

### Offline Nodes
By default, ProxPatch only patches when every node is online. Setting `ignore_all_nodes_online: True` overrides this check.

What happens when it's `True`:

- **Offline nodes:** they're logged as a warning and left out of the cycle. Their version isn't checked, they aren't patched, and they aren't rebooted, since ProxPatch can't reach them anyway.
- **Quorum:** the cluster must still be quorate. That check isn't affected by this option.
- **Quorum safeguard:** the cycle is aborted if taking one more node down for its reboot would lose quorum. Without quorum, HA nodes fence themselves, which would bring down the remaining cluster. In practice:

| Nodes | Online | Patching allowed?             |
| ----- | ------ | ----------------------------- |
| 5     | 4      | yes (3 of 5 stay up)          |
| 5     | 3      | no                            |
| 4     | 3      | no (2 of 4 is not a majority) |
| 3     | 2      | no                            |

### Ceph
On hyper-converged clusters, ProxPatch runs `ceph osd set-group noout <node>` via SSH on the node right after enabling maintenance mode, so its OSDs are not marked out and no rebalancing starts during the reboot. When maintenance mode is disabled, `ceph osd unset-group noout <node>` is run again. If Ceph is not configured on the node (no `ceph` binary or no `/etc/pve/ceph.conf`), this is logged and all Ceph actions are skipped. Set `ceph_support: False` to skip all Ceph handling.

## systemd Unit
The service is shipped as `/lib/systemd/system/proxpatch.service`:

```ini
[Unit]
Description=ProxPatch - An automated rolling patch manager for Proxmox clusters
After=network-online.target pve-cluster.service pveproxy.service
Wants=network-online.target pveproxy.service

[Service]
ExecStart=/usr/bin/proxpatch
KillMode=process
Restart=on-failure
RestartSec=60

[Install]
WantedBy=multi-user.target
```

## CLI Options
| Option            | Description                                                         |
| ----------------- | ------------------------------------------------------------------- |
| `-c`, `--config`  | Custom configuration file path                                      |
| `-d`, `--debug`   | Run in debug mode                                                   |
| `--patch-now`     | Run a single patch cycle immediately and exit (alias: `--once`)     |
| `--dry-run`       | Only show what would be done; no changes are made                   |

## Enable Debug Mode
To enable debug mode, run ProxPatch with the `-d` flag. This will provide more detailed output for troubleshooting and monitoring the patching process. When using systemd, create an override with `systemctl edit proxpatch`:

```
[Service]
ExecStart=
ExecStart=/usr/bin/proxpatch -d
```

ProxPatch logs to syslog and to stderr; as a service the output is available via `journalctl -u proxpatch`.
