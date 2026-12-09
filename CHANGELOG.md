# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html) by using the [Changelog Fragments Creator](https://github.com/gyptazy/changelog-fragments-creator) versioning scheme.

### Added

  - Add dry-run (-n) and single cycle (-o) CLI options (@gyptazy).
  - Add patch now CLI option for immediate security patching (@gyptazy).
  - Add Ceph awareness (wait for clean PGs, set noout during reboots) (@gyptazy).
  - Add state file to finish interrupted work, e.g. after ProxPatch rebooted its own node (@gyptazy).
  - Add reboot detection for kernel/glibc updates and kernel mismatches (@gyptazy).
  - Add migrating non-HA guests back after the reboot (@gyptazy).

### Changed

  - Requires Proxmox VE 9.3 or later
  - Switched to Proxmox API maintenance mode
  - Balances only HA workloads anymore!
  - Sets Ceph OSD to out/in by default
  - Use the local Proxmox API (pvesh) for all cluster operations; SSH is only used for dist-upgrade and reboot checks (@gyptazy).
  - Process nodes one after another (update, evacuate, reboot) with the local node last (@gyptazy).
  - Wait for the node to be fully evacuated (HA and non-HA guests, migration tasks) before rebooting (@gyptazy).
  - Load /etc/proxpatch/proxpatch.yaml by default (@gyptazy).

### Fixed

  - Fix disabling maintenance mode before the rebooted node was back online (@gyptazy).
  - Fix ExecReload in systemd unit stopping the service (@gyptazy).

## [0.1.3] - 2026-06-08

### Added

- Allow exclusion of nodes from being patched (@gyptazy). [#14]

### Fixed

- Fix logger reinitialization in loop causing crash of ProxPatch (@gyptazy). [#10]
- Fix unknown variant issue from undefined items in PVE resources (@gyptazy). [#12]
- Fix the optional evaluation of the config file (@gyptazy). [#13]
- Fix variable initialization with defaults vars (@gyptazy).

## [0.1.2] - 2026-03-19

### Changed

- Adjust systemd unit file to not load config file (@gyptazy). [#8]

## [0.1.0] - 2026-02-23

### Added

- Initial release of ProxPatch (@gyptazy). [#5]