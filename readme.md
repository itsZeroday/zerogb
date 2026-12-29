# ZeroGB

A Game Boy Color emulator written in Rust, built to explore systems programming, computer architecture, hardware emulation, and the internals of handheld gaming systems.

ZeroGB is an independently developed educational project with an emphasis on modular architecture, hardware behavior, automated testing, and maintainable code.

**Status:** Active Development

## License

ZeroGB is licensed under the MIT License.
See [LICENSE](LICENSE) for details.

Copyright (c) 2026 Marcus Clarahan.

## Features

- Sharp SM83 CPU instruction decoding and execution
- Primary and CB-prefixed instruction handling
- 8-bit and 16-bit register operations
- Memory mapping and cartridge header parsing
- Memory bank controller support
- Interrupt handling and timer emulation
- Cycle-based hardware synchronization
- Background, window, and sprite rendering
- Game Boy Color graphics and palette support
- Joypad input handling
- Framebuffer rendering
- Hardware diagnostics
- Automated unit and integration testing

## Development Roadmap

- [x] Cartridge header parsing
- [x] CPU instruction execution
- [x] Memory bus implementation
- [x] Interrupt handling
- [x] Timer emulation
- [x] Memory bank switching
- [x] Picture Processing Unit (PPU)
- [x] Game Boy Color rendering
- [x] Joypad input
- [x] Hardware diagnostic tools
- [ ] Audio accuracy improvements
- [x] Improved desktop user interface
- [ ] Configurable keyboard and controller bindings
- [ ] Fast-forward functionality
- [ ] Save states
- [ ] ROM library management
- [ ] Expanded compatibility testing
- [ ] Cross-platform release builds

## Architecture

ZeroGB separates individual hardware components into dedicated modules, allowing each subsystem to be developed, tested, and debugged independently.

    Cartridge
        |
        v
    Memory Bus <----> CPU
        |
        +---- PPU ----> Framebuffer
        +---- APU ----> Audio Output
        +---- Timers
        +---- Interrupt Controller
        +---- Joypad

### Core Components

| Component | Responsibility |
| --- | --- |
| CPU | Instruction decoding, execution, registers, and flags |
| Memory Bus | Address mapping and hardware communication |
| Cartridge | ROM parsing and memory bank controllers |
| PPU | Background, window, sprite, and framebuffer rendering |
| APU | Audio channels and sound processing |
| Timers | Hardware counter and timing behavior |
| Interrupts | Interrupt requests and execution |
| Joypad | Player input |
| Frontend | Display, input, and application interaction |

## Getting Started

### Prerequisites

- Rust
- Cargo
- A legally obtained Game Boy or Game Boy Color ROM

### Building from Source

```bash
git clone https://github.com/itsZeroday/zerogb.git
cd zerogb
cargo build --release
```

### Running ZeroGB

```bash
cargo run --release -- /path/to/game.gbc
```

### Running Tests

```bash
cargo test
```

### Development Checks

```bash
cargo check
cargo fmt --check
cargo clippy
```

## Technical Objectives

ZeroGB was created as a practical exploration of low-level software engineering concepts, including:

- CPU architecture and instruction sets
- Binary and hexadecimal representation
- Bitwise operations and register manipulation
- Memory-mapped I/O
- Hardware timing and synchronization
- State machines
- Graphics pipelines
- Rust ownership and memory safety
- Modular software architecture
- Automated testing and debugging

The long-term objective is to develop ZeroGB into a dependable, user-friendly emulator, with potential future expansion into additional handheld systems.

## Development Philosophy

ZeroGB is developed incrementally, with individual hardware features implemented and tested before progressing to more complex subsystems.

Accuracy, maintainability, and understanding the underlying hardware are central to the development process.

## Technical References

- [Pan Docs](https://gbdev.io/pandocs/) — Game Boy hardware documentation
- [GBDev](https://gbdev.io/) — Game Boy development resources

## Known Limitations

ZeroGB is currently under active development. Game compatibility, hardware timing, audio accuracy, and frontend functionality are still being improved.

Successful execution of individual games does not guarantee complete hardware accuracy or compatibility.

## License

See the LICENSE file for licensing information.

## Disclaimer

ZeroGB is an independent project and is not affiliated with, endorsed by, or associated with Nintendo.

No commercial game ROMs, proprietary firmware, or copyrighted boot ROMs are distributed with this project. Users are responsible for providing their own legally obtained software.

## Author

**Marcus Clarahan (itsZeroday)**

- [GitHub](https://github.com/itsZeroday)
- [Portfolio](https://resume.itszero.day)
