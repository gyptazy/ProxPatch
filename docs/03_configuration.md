# Configuration
ProxPatch is designed to work out of the box with minimal setup. In most environments, **no configuration is required**.

- ProxPatch only needs to be installed on **one** Proxmox VE node per cluster.
- From that node, it automatically discovers all other nodes in the cluster and orchestrates patching, migrations, and reboots.

By default, ProxPatch uses what already exists in a standard Proxmox cluster setup:

- The local `pvesh` binary for all API calls (cluster discovery, versions, package lists, maintenance mode, Ceph OSDs, reboots). No API tokens are required.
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
# Mark the Ceph OSDs of a node out/in while it is in maintenance (default: True).
ceph_support: True
```

### Guests That Are Not HA-Managed
Maintenance mode only moves HA-managed guests. ProxPatch does not migrate other guests; running non-HA guests are listed as a warning before the reboot and are affected by it. Add guests that must keep running to HA.

### Ceph
On hyper-converged clusters, ProxPatch marks all OSDs of a node as `out` right after enabling maintenance mode and marks them `in` again when maintenance mode is disabled. If Ceph is not installed, this is logged and all Ceph actions are skipped. Set `ceph_support: False` to skip all Ceph OSD handling.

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
