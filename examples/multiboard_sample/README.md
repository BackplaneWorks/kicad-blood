# Multi-Board Sample Project

Minimal public two-board mezzanine system for CLI, IPC, and FFI integration QA:

- `carrier/`: 60 × 40 × 1.6 mm carrier board with top 1×04 mezzanine header `J1` (`+3V3`, `GND`, `I2C_SDA`, `I2C_SCL`) and pull-up `R1`.
- `daughter/`: 30 × 20 × 1.6 mm sensor board with bottom 1×04 mating socket `J1` and I2C sensor `U1`.
- `system.kicad_mbsch`: multi-board system schematic linking `carrier:J1` ↔ `daughter:J1` (`CONN_MEZZ`).
- `system.kicad_mbasm`: 3D board assembly mating `carrier:J1` and `daughter:J1` at a 10.0 mm standoff (`MATE_J1`).
