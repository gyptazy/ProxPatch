# Configuration
ProxPatch is designed to work out of the box with minimal setup. In most environments, **no configuration is required**.

- ProxPatch only needs to be installed on **one** Proxmox VE node per cluster.
- From that node, it automatically discovers all other nodes in the cluster and orchestrates patching, migrations, and reboots.

By default, ProxPatch uses what already exists in a standard Proxmox cluster setup:

- The local `pvesh` binary for all API calls (cluster discovery, package lists, maintenance mode, migrations, reboots). No API tokens are required.
- The cluster's existing SSH keys and trust relationships to connect to other nodes as **`root`**. SSH is only used to run `apt-get dist-upgrade` and to check whether a reboot is required.

If your cluster was created normally, you can run ProxPatch immediately after installing it.

## Config File
ProxPatch reads `/etc/proxpatch/proxpatch.yaml` if it exists. A different file can be passed with `-c`. The file is re-read at the start of every patch cycle, so changes apply without a restart.

All keys are optional. Omitted keys use the defaults shown here:

```yaml /etc/proxpatch/proxpatch.yaml
# SSH user for connections to the nodes. Non-root users need passwordless sudo.
ssh_user: root
# Do not stop/start ProxLB while nodes are rebooted.
deactivate_proxlb: false
# Nodes that are never patched, rebooted, or used as migration targets.
excluded_nodes: []
# Hours between two patch cycles.
interval_hours: 6
# Package name prefixes that require a reboot when they are upgraded.
reboot_packages:
  - proxmox-kernel-
  - proxmox-default-kernel
  - pve-kernel-
  - linux-image-
  - libc6
  - libc-bin
# Migrate non-HA guests back to their original node after the reboot.
migrate_back: true
# Allow restart-migration (short downtime) of running non-HA containers.
# If disabled, nodes with running non-HA containers are not rebooted.
container_restart_migration: false
# Timeouts in seconds.
evacuation_timeout_secs: 1800
reboot_timeout_secs: 900
ceph_timeout_secs: 1800
# Progress file used to finish interrupted work (e.g. after ProxPatch rebooted its own node).
state_file: /var/lib/proxpatch/state.json
```

Unknown keys are rejected, so a typo results in an error instead of being silently ignored.

### SSH User
If `ssh_user` is not `root`:
* ProxPatch will SSH into other nodes using that user
* Privileged commands are executed via `sudo`

The user must:
* Have passwordless sudo privileges for the commands below
* Be able to SSH to all cluster nodes

Example sudoers entry for a custom user named `proxpatch`:

```
# Allow proxpatch to run required patch commands without password
User_Alias PROXPATCH = proxpatch

Cmnd_Alias PROXPATCH_CMDS = \
    /usr/bin/apt-get -y -o Dpkg\:\:Options\:\:\=--force-confdef -o Dpkg\:\:Options\:\:\=--force-confold dist-upgrade, \
    /usr/bin/touch /var/run/reboot-required

PROXPATCH ALL=(root) NOPASSWD:SETENV: PROXPATCH_CMDS
```

`SETENV` is required because the upgrade runs with `DEBIAN_FRONTEND=noninteractive`. API calls (`pvesh`) are executed locally by the ProxPatch service and do not need sudo on the remote nodes.

### Excluded Nodes
If `excluded_nodes` is defined:
* ProxPatch will completely ignore those cluster nodes
* Excluded nodes will not be patched, rebooted, or used as migration targets

Excluded nodes still have to be online: ProxPatch only reboots a node when every cluster member is online.

### Guests That Are Not HA-Managed
Maintenance mode only moves HA-managed guests. ProxPatch live-migrates running VMs that are not HA-managed itself, to the node with the most free memory. If they don't fit, the node is not rebooted.

Containers cannot be live-migrated. Running non-HA containers prevent a reboot unless `container_restart_migration` is enabled, in which case they are restart-migrated (short downtime). Adding them to HA is the recommended alternative.

### Ceph
If `/etc/pve/ceph.conf` exists, ProxPatch only reboots a node when all placement groups are `active+clean`, sets the `noout` flag during the reboot, and waits for Ceph to recover before the next node.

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
| Option             | Description                                                    |
| ------------------ | -------------------------------------------------------------- |
| `-c`, `--config`   | Custom configuration file path                                 |
| `-d`, `--debug`    | Run in debug mode                                              |
| `-n`, `--dry-run`  | Only show what would be done; no changes are made (implies `--once`) |
| `-o`, `--once`     | Run a single patch cycle and exit                              |

## Enable Debug Mode
To enable debug mode, run ProxPatch with the `-d` flag. This will provide more detailed output for troubleshooting and monitoring the patching process. When using systemd, create an override with `systemctl edit proxpatch`:

```
[Service]
ExecStart=
ExecStart=/usr/bin/proxpatch -d
```

When started from a terminal, ProxPatch logs to stderr; as a service it logs to the systemd journal (`journalctl -u proxpatch`).
