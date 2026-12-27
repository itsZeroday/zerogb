mod oam_dma;
mod vram_dma;
mod wram;

use self::oam_dma::OamDma;
use self::vram_dma::VramDma;
use self::wram::WorkRam;
use crate::StereoSample;
use crate::apu::Apu;
use crate::cartridge::Cartridge;
use crate::clock::{CpuSpeed, HardwareClock, RtcPacer, RunSpeed};
use crate::joypad::{Buttons, Joypad};
use crate::model::Model;
use crate::ppu::Ppu;
use crate::ppu::PpuMode;
use crate::serial::Serial;
use crate::timer::Timer;

const HRAM_SIZE: usize = 0x7F;

const INTERRUPT_MASK: u8 = 0x1F;

const VBLANK_INTERRUPT_MASK: u8 = 0x01;
const STAT_INTERRUPT_MASK: u8 = 0x02;
const TIMER_INTERRUPT_MASK: u8 = 0x04;
const JOYPAD_INTERRUPT_MASK: u8 = 0x10;

const JOYP_ADDRESS: u16 = 0xFF00;

const KEY1_ADDRESS: u16 = 0xFF4D;
const KEY1_SPEED_MASK: u8 = 0x80;
const KEY1_PREPARE_MASK: u8 = 0x01;
const KEY1_UNUSED_MASK: u8 = 0x7E;

const VBK_ADDRESS: u16 = 0xFF4F;
const VBK_UNUSED_MASK: u8 = 0xFE;

const SVBK_ADDRESS: u16 = 0xFF70;

const OAM_DMA_ADDRESS: u16 = 0xFF46;
const OAM_START_ADDRESS: u16 = 0xFE00;

const VRAM_DMA_BLOCK_SIZE: u16 = 16;
const VRAM_DMA_BLOCK_DOTS: u32 = 32;

const SERIAL_INTERRUPT_MASK: u8 = 0x08;
const SERIAL_CAPTURE_LIMIT: usize = 64 * 1024;

/// Connects the Game Boy's hardware components.
#[derive(Debug)]
pub struct Bus {
    cartridge: Cartridge,

    wram: WorkRam,
    hram: [u8; HRAM_SIZE],

    interrupt_enable: u8,
    interrupt_flags: u8,

    clock: HardwareClock,
    rtc_pacer: RtcPacer,

    cpu_speed: CpuSpeed,
    speed_switch_armed: bool,
    cgb_features_enabled: bool,
    cgb_hardware: bool,

    ppu: Ppu,
    timer: Timer,
    joypad: Joypad,
    serial: Serial,
    apu: Apu,
    oam_dma: OamDma,
    vram_dma: VramDma,
    vram_dma_stall_dots: u32,

    serial_capture: Option<Vec<u8>>,
    serial_capture_dropped: u64,

    #[cfg(test)]
    flat_test_memory: Option<Box<[u8]>>,
}

impl Bus {
    /// Creates a CGB memory bus containing a loaded cartridge.
    pub fn new(cartridge: Cartridge) -> Self {
        Self::with_model(cartridge, Model::Cgb)
    }

    /// Creates a memory bus for the selected hardware model.
    pub fn with_model(cartridge: Cartridge, model: Model) -> Self {
        let cgb_features_enabled =
            matches!(model, Model::Cgb) && cartridge.rom()[0x0143] & 0x80 != 0;

        Self {
            cartridge,
            wram: WorkRam::new(),
            hram: [0; HRAM_SIZE],

            interrupt_enable: 0,
            interrupt_flags: 0,

            clock: HardwareClock::new(),
            rtc_pacer: RtcPacer::default(),

            cpu_speed: CpuSpeed::Normal,
            speed_switch_armed: false,
            cgb_features_enabled,
            cgb_hardware: matches!(model, Model::Cgb),

            ppu: Ppu::post_boot_with_mode(cgb_features_enabled),
            timer: Timer::new(model),
            joypad: Joypad::post_boot(),
            oam_dma: OamDma::new(),
            vram_dma: VramDma::new(),
            vram_dma_stall_dots: 0,
            serial: Serial::new(cgb_features_enabled),
            apu: Apu::post_boot(model),
            serial_capture: None,
            serial_capture_dropped: 0,

            #[cfg(test)]
            flat_test_memory: None,
        }
    }

    /// Returns whether an OAM DMA transfer is in progress.
    pub fn oam_dma_active(&self) -> bool {
        self.oam_dma.active()
    }

    /// Returns the number of completed OAM DMA transfers.
    pub fn completed_oam_dma_transfers(&self) -> u64 {
        self.oam_dma.completed_transfers()
    }

    /// Returns a read-only reference to the hardware clock.
    pub fn clock(&self) -> &HardwareClock {
        &self.clock
    }

    /// Returns a read-only reference to the PPU.
    pub fn ppu(&self) -> &Ppu {
        &self.ppu
    }

    /// Returns a read-only reference to the hardware timer.
    pub fn timer(&self) -> &Timer {
        &self.timer
    }

    /// Updates the physical joypad button state.
    ///
    /// Returns true when a falling edge generates
    /// a joypad interrupt request.
    pub(crate) fn set_buttons(&mut self, buttons: Buttons) -> bool {
        // Preserve independent CPU reference testing.
        #[cfg(test)]
        if self.flat_test_memory.is_some() {
            return false;
        }

        let interrupt_requested = self.joypad.set_buttons(buttons);

        if interrupt_requested {
            self.request_interrupt(JOYPAD_INTERRUPT_MASK);
        }

        interrupt_requested
    }

    /// Returns the current CPU clock speed.
    pub fn cpu_speed(&self) -> CpuSpeed {
        self.cpu_speed
    }

    /// Returns whether a CPU speed switch is armed.
    pub fn speed_switch_armed(&self) -> bool {
        self.speed_switch_armed
    }

    /// Returns whether CGB-specific hardware features are enabled.
    pub fn cgb_features_enabled(&self) -> bool {
        self.cgb_features_enabled
    }

    /// Reads the CGB speed-switching register.
    fn read_key1(&self) -> u8 {
        if !self.cgb_features_enabled {
            return 0xFF;
        }

        let speed = match self.cpu_speed {
            CpuSpeed::Normal => 0,
            CpuSpeed::Double => KEY1_SPEED_MASK,
        };

        let armed = u8::from(self.speed_switch_armed);

        KEY1_UNUSED_MASK | speed | armed
    }

    /// Writes the CGB speed-switching register.
    fn write_key1(&mut self, value: u8) {
        if !self.cgb_features_enabled {
            return;
        }

        self.speed_switch_armed = value & KEY1_PREPARE_MASK != 0;
    }

    /// Applies hardware side effects of entering STOP.
    ///
    /// Returns true when STOP performs a CGB speed switch
    /// instead of suspending CPU execution.
    pub(crate) fn complete_stop(&mut self) -> bool {
        // Preserve isolated CPU reference testing.
        #[cfg(test)]
        if self.flat_test_memory.is_some() {
            return false;
        }

        // Reset the divider through the timer implementation.
        self.write_byte(0xFF04, 0);

        if !self.cgb_features_enabled || !self.speed_switch_armed {
            return false;
        }

        self.cpu_speed = match self.cpu_speed {
            CpuSpeed::Normal => CpuSpeed::Double,
            CpuSpeed::Double => CpuSpeed::Normal,
        };

        self.speed_switch_armed = false;

        true
    }

    /// Advances hardware using elapsed CPU cycles.
    pub(crate) fn advance_hardware(&mut self, mut cycles: u32) {
        // Preserve independent CPU test isolation.
        #[cfg(test)]
        if self.flat_test_memory.is_some() {
            self.advance_hardware_chunk(cycles);
            return;
        }

        while cycles > 0 {
            let until_edge = self.timer.cycles_until_apu_edge(self.cpu_speed);

            let chunk = cycles.min(until_edge);

            self.advance_hardware_chunk(chunk);

            cycles -= chunk;
        }
    }

    /// Advances hardware without crossing an APU edge.
    fn advance_hardware_chunk(&mut self, cycles: u32) {
        let dots = self.clock.advance(cycles, self.cpu_speed);

        // Preserve independent CPU test isolation.
        #[cfg(test)]
        if self.flat_test_memory.is_some() {
            return;
        }

        // Compensate the cartridge RTC for host fast-forward.
        let rtc_dots = self.rtc_pacer.advance(dots);

        self.cartridge.advance_rtc(rtc_dots);

        // OAM DMA operates using CPU T-cycles.
        self.advance_oam_dma(cycles);

        // Serial communication operates using CPU T-cycles.
        if let Some(outgoing) = self.serial.advance(cycles) {
            self.complete_serial_transfer(outgoing);
        }

        // APU waveform generators use hardware dots.
        self.apu.advance(dots);

        // Determine APU divider edges before advancing time.
        let apu_edges = self.timer.apu_falling_edges(cycles, self.cpu_speed);

        // The timer operates using CPU T-cycles.
        let timer_interrupts = self.timer.advance(cycles);

        // Clock the APU for every divider falling edge.
        for _ in 0..apu_edges {
            self.apu.clock_frame_sequencer();
        }

        // The PPU operates using hardware dots.
        let ppu_events = self.ppu.advance(dots);

        if timer_interrupts > 0 {
            self.request_interrupt(TIMER_INTERRUPT_MASK);
        }

        if ppu_events.vblank_entries > 0 {
            self.request_interrupt(VBLANK_INTERRUPT_MASK);
        }

        if ppu_events.stat_interrupts > 0 {
            self.request_interrupt(STAT_INTERRUPT_MASK);
        }
    }

    /// Enables a flat 64 KiB address space for isolated CPU tests.
    ///
    /// Existing flat memory and elapsed hardware time are reset
    /// when this method is called again.
    #[cfg(test)]
    pub(crate) fn enable_flat_test_memory(&mut self) {
        self.clock = HardwareClock::new();

        self.cpu_speed = CpuSpeed::Normal;
        self.speed_switch_armed = false;

        match &mut self.flat_test_memory {
            Some(memory) => memory.fill(0),

            None => {
                self.flat_test_memory = Some(vec![0; 0x10000].into_boxed_slice());
            }
        }
    }

    /// Reads a byte from the CPU address space.
    /// Reads a byte from the CPU address space.
    pub fn read_byte(&self, address: u16) -> u8 {
        #[cfg(test)]
        if let Some(memory) = &self.flat_test_memory {
            return memory[usize::from(address)];
        }

        match address {
            // Cartridge ROM.
            0x0000..=0x7FFF => self.cartridge.read_byte(address),

            // Video RAM.
            0x8000..=0x9FFF => self.ppu.read_vram(address),

            // External cartridge RAM.
            0xA000..=0xBFFF => self.cartridge.read_byte(address),

            // Work RAM.
            0xC000..=0xDFFF => self.wram.read(address),

            // Echo RAM mirrors the currently mapped work RAM.
            0xE000..=0xFDFF => self.wram.read(address - 0x2000),

            // Object Attribute Memory.
            0xFE00..=0xFE9F => {
                if self.oam_dma.active() {
                    0xFF
                } else {
                    self.ppu.read_oam(address)
                }
            }

            // Unusable memory.
            0xFEA0..=0xFEFF => 0xFF,

            // Joypad input register.
            JOYP_ADDRESS => self.joypad.read(),

            // Serial communication registers.
            0xFF01..=0xFF02 => self.serial.read_register(address),

            // Hardware timer registers.
            0xFF04..=0xFF07 => self.timer.read_register(address),

            // Interrupt flags.
            0xFF0F => self.interrupt_flags | 0xE0,

            // LCD registers, excluding OAM DMA.
            0xFF40..=0xFF45 | 0xFF47..=0xFF4B => self.ppu.read_register(address),

            // CGB speed-switching register.
            KEY1_ADDRESS => self.read_key1(),

            // CGB VRAM bank selection.
            VBK_ADDRESS => self.read_vbk(),
            // CGB color palette registers.
            0xFF68..=0xFF6B => self.read_cgb_palette(address),

            // High RAM.
            0xFF80..=0xFFFE => self.hram[(address - 0xFF80) as usize],

            // Interrupt enable.
            0xFFFF => self.interrupt_enable,

            // OAM DMA register.
            OAM_DMA_ADDRESS => self.oam_dma.read_register(),

            // CGB VRAM DMA registers.
            0xFF51..=0xFF55 if self.cgb_features_enabled => self.vram_dma.read_register(address),

            // CGB work RAM bank selection.
            SVBK_ADDRESS if self.cgb_features_enabled => self.wram.read_bank_register(),

            // Audio processing unit registers.
            0xFF10..=0xFF3F => self.apu.read_register(address),

            // CGB digital audio output for channels 1 and 2.
            0xFF76 if self.cgb_features_enabled => self.apu.pulse_pcm(),

            // CGB digital audio output for channels 3 and 4.
            0xFF77 if self.cgb_features_enabled => self.apu.pcm34(),

            // Unimplemented memory regions.
            _ => 0xFF,
        }
    }

    /// Writes a byte to the CPU address space.
    pub fn write_byte(&mut self, address: u16, value: u8) {
        #[cfg(test)]
        if let Some(memory) = &mut self.flat_test_memory {
            memory[usize::from(address)] = value;
            return;
        }

        match address {
            // Cartridge ROM and banking registers.
            0x0000..=0x7FFF => {
                self.cartridge.write_byte(address, value);
            }

            // Video RAM.
            0x8000..=0x9FFF => {
                self.ppu.write_vram(address, value);
            }

            // External cartridge RAM.
            0xA000..=0xBFFF => {
                self.cartridge.write_byte(address, value);
            }

            // Work RAM.
            0xC000..=0xDFFF => {
                self.wram.write(address, value);
            }

            // Echo RAM.
            0xE000..=0xFDFF => {
                self.wram.write(address - 0x2000, value);
            }

            // Object Attribute Memory.
            0xFE00..=0xFE9F => {
                if !self.oam_dma.active() {
                    self.ppu.write_oam(address, value);
                }
            }

            // Ignore writes to unusable memory.
            0xFEA0..=0xFEFF => {}

            // Joypad input register.
            JOYP_ADDRESS => {
                if self.joypad.write(value) {
                    self.request_interrupt(JOYPAD_INTERRUPT_MASK);
                }
            }

            // Serial communication registers.
            0xFF01..=0xFF02 => {
                self.serial.write_register(address, value);
            }

            // Hardware timer registers.
            0xFF04..=0xFF07 => {
                let previous_apu_signal = self.timer.apu_divider_signal(self.cpu_speed);

                self.timer.write_register(address, value);

                // Resetting DIV can produce an APU falling edge.
                if address == 0xFF04
                    && previous_apu_signal
                    && !self.timer.apu_divider_signal(self.cpu_speed)
                {
                    self.apu.clock_frame_sequencer();
                }
            }

            // Interrupt flags.
            0xFF0F => {
                self.interrupt_flags = value & INTERRUPT_MASK;
            }

            // LCD registers, excluding OAM DMA.
            0xFF40..=0xFF45 | 0xFF47..=0xFF4B => {
                let stat_requested = self.ppu.write_register(address, value);

                if stat_requested {
                    self.request_interrupt(STAT_INTERRUPT_MASK);
                }
            }

            // CGB speed-switching register.
            KEY1_ADDRESS => self.write_key1(value),

            // CGB VRAM bank selection.
            VBK_ADDRESS => self.write_vbk(value),

            // CGB color palette registers.
            0xFF68..=0xFF6B => self.write_cgb_palette(address, value),

            // High RAM.
            0xFF80..=0xFFFE => {
                self.hram[(address - 0xFF80) as usize] = value;
            }

            // Interrupt enable.
            0xFFFF => {
                self.interrupt_enable = value;
            }

            // Start an OAM DMA transfer.
            OAM_DMA_ADDRESS => self.oam_dma.start(value),

            // CGB VRAM DMA registers.
            0xFF51..=0xFF55 if self.cgb_features_enabled => {
                self.write_vram_dma(address, value);
            }

            // CGB work RAM bank selection.
            SVBK_ADDRESS if self.cgb_features_enabled => {
                self.wram.select_bank(value);
            }

            // Audio processing unit registers.
            0xFF10..=0xFF3F => {
                self.apu.write_register(address, value);
            }

            // Ignore writes to unimplemented memory.
            _ => {}
        }
    }

    /// Returns interrupts that are both enabled and requested.
    pub fn pending_interrupts(&self) -> u8 {
        #[cfg(test)]
        if self.flat_test_memory.is_some() {
            return 0;
        }

        self.interrupt_enable & self.interrupt_flags & INTERRUPT_MASK
    }

    /// Reads a 16-bit little-endian value from memory.
    pub fn read_word(&self, address: u16) -> u16 {
        let low = self.read_byte(address);
        let high = self.read_byte(address.wrapping_add(1));

        u16::from_le_bytes([low, high])
    }

    /// Requests one or more hardware interrupts.
    pub fn request_interrupt(&mut self, mask: u8) {
        self.interrupt_flags |= mask & INTERRUPT_MASK;
    }

    /// Acknowledges one or more interrupt requests.
    pub fn acknowledge_interrupt(&mut self, mask: u8) {
        self.interrupt_flags &= !(mask & INTERRUPT_MASK);
    }

    /// Writes a 16-bit little-endian value to memory.
    pub fn write_word(&mut self, address: u16, value: u16) {
        let [low, high] = value.to_le_bytes();

        self.write_byte(address, low);
        self.write_byte(address.wrapping_add(1), high);
    }

    /// Returns a read-only reference to the loaded cartridge.
    pub fn cartridge(&self) -> &Cartridge {
        &self.cartridge
    }

    /// Returns mutable cartridge access for emulator coordination.
    pub(crate) fn cartridge_mut(&mut self) -> &mut Cartridge {
        &mut self.cartridge
    }

    /// Reads the CGB VRAM bank selection register.
    fn read_vbk(&self) -> u8 {
        if !self.cgb_hardware {
            return 0xFF;
        }

        if !self.cgb_features_enabled {
            return VBK_UNUSED_MASK;
        }

        VBK_UNUSED_MASK | self.ppu.selected_vram_bank()
    }

    /// Writes the CGB VRAM bank selection register.
    fn write_vbk(&mut self, value: u8) {
        if self.cgb_features_enabled {
            self.ppu.select_vram_bank(value);
        }
    }
    /// Reads a CGB color palette register.
    fn read_cgb_palette(&self, address: u16) -> u8 {
        if !self.cgb_features_enabled {
            return 0xFF;
        }

        self.ppu.read_color_palette(address)
    }

    /// Writes a CGB color palette register.
    fn write_cgb_palette(&mut self, address: u16, value: u8) {
        if self.cgb_features_enabled {
            self.ppu.write_color_palette(address, value);
        }
    }

    /// Reads a source byte for an OAM DMA transfer.
    fn read_oam_dma_source(&self, address: u16) -> u8 {
        match address {
            // DMA reads VRAM independently of CPU access checks.
            0x8000..=0x9FFF => self.ppu.dma_read_vram(address),

            // Cartridge ROM, cartridge RAM, and work RAM.
            0x0000..=0x7FFF | 0xA000..=0xDFFF => self.read_byte(address),

            // Provisional handling of unsupported source pages.
            _ => 0xFF,
        }
    }

    /// Advances the OAM DMA controller and transfers available bytes.
    fn advance_oam_dma(&mut self, cycles: u32) {
        if !self.oam_dma.active() {
            return;
        }

        let source_base = u16::from(self.oam_dma.read_register()) << 8;

        let offsets = self.oam_dma.advance(cycles);

        for offset in offsets {
            let source = source_base + offset;
            let destination = OAM_START_ADDRESS + offset;

            let value = self.read_oam_dma_source(source);

            self.ppu.dma_write_oam(destination, value);
        }
    }

    /// Reads a source byte for CGB VRAM DMA.
    fn read_vram_dma_source(&self, address: u16) -> u8 {
        match address {
            0x0000..=0x7FFF | 0xA000..=0xDFFF => self.read_byte(address),

            // Invalid source regions.
            _ => 0xFF,
        }
    }

    /// Transfers one sixteen-byte block into VRAM.
    fn transfer_vram_dma_block(&mut self) {
        let Some((source, destination)) = self.vram_dma.next_block() else {
            return;
        };

        for offset in 0..VRAM_DMA_BLOCK_SIZE {
            let value = self.read_vram_dma_source(source.wrapping_add(offset));

            self.ppu.dma_write_vram(destination + offset, value);
        }

        self.vram_dma_stall_dots += VRAM_DMA_BLOCK_DOTS;
    }

    /// Handles writes to the CGB VRAM DMA controller.
    fn write_vram_dma(&mut self, address: u16, value: u8) {
        self.vram_dma
            .write_register(address, value, self.ppu.lcd_enabled());

        // General-purpose DMA transfers the entire region
        // before the next CPU instruction can execute.
        while self.vram_dma.general_active() {
            self.transfer_vram_dma_block();
        }
    }

    /// Advances pending VRAM DMA stall time.
    ///
    /// Returns the additional CPU T-cycles consumed.
    fn advance_vram_dma_stall(&mut self) -> u32 {
        let dots = std::mem::take(&mut self.vram_dma_stall_dots);

        if dots == 0 {
            return 0;
        }

        let cycles = match self.cpu_speed {
            CpuSpeed::Normal => dots,
            CpuSpeed::Double => dots * 2,
        };

        self.advance_hardware(cycles);

        cycles
    }

    /// Advances CPU execution time and associated DMA stalls.
    ///
    /// Returns additional CPU T-cycles consumed by VRAM DMA.
    pub(crate) fn advance_cpu_cycles(&mut self, cycles: u32) -> u32 {
        // Preserve the fast path when VRAM DMA is inactive.
        if !self.vram_dma.hblank_active() && self.vram_dma_stall_dots == 0 {
            self.advance_hardware(cycles);

            return 0;
        }

        let mut remaining = cycles;
        let mut stalled_cycles = 0;

        while remaining > 0 {
            // Smaller timing increments are required while
            // HDMA is waiting for a visible HBlank.
            let chunk = if self.vram_dma.hblank_active() {
                remaining.min(4)
            } else {
                remaining
            };

            let previous_mode = self.ppu.mode();

            self.advance_hardware(chunk);

            remaining -= chunk;

            if self.vram_dma.hblank_active()
                && self.ppu.lcd_enabled()
                && previous_mode != PpuMode::HBlank
                && self.ppu.mode() == PpuMode::HBlank
            {
                self.transfer_vram_dma_block();
            }

            stalled_cycles += self.advance_vram_dma_stall();
        }

        stalled_cycles
    }

    /// Returns whether HBlank DMA is active.
    pub fn hblank_dma_active(&self) -> bool {
        self.vram_dma.hblank_active()
    }

    /// Returns the number of transferred VRAM DMA blocks.
    pub fn vram_dma_transferred_blocks(&self) -> u64 {
        self.vram_dma.transferred_blocks()
    }

    /// Returns the currently selected physical WRAM bank.
    pub fn selected_wram_bank(&self) -> u8 {
        self.wram.selected_bank()
    }

    /// Handles a completed serial transfer.
    fn complete_serial_transfer(&mut self, outgoing: u8) {
        self.request_interrupt(SERIAL_INTERRUPT_MASK);

        if let Some(buffer) = &mut self.serial_capture {
            if buffer.len() < SERIAL_CAPTURE_LIMIT {
                buffer.push(outgoing);
            } else {
                self.serial_capture_dropped = self.serial_capture_dropped.saturating_add(1);
            }
        }
    }

    /// Enables or disables serial output capture.
    ///
    /// Disabling capture discards any buffered output.
    pub fn set_serial_capture(&mut self, enabled: bool) {
        if enabled {
            self.serial_capture.get_or_insert_with(Vec::new);
        } else {
            self.serial_capture = None;
            self.serial_capture_dropped = 0;
        }
    }

    /// Takes captured serial bytes and the number of bytes
    /// discarded because the capture buffer was full.
    pub fn take_serial_output(&mut self) -> (Vec<u8>, u64) {
        let output = self
            .serial_capture
            .as_mut()
            .map(std::mem::take)
            .unwrap_or_default();

        let dropped = std::mem::take(&mut self.serial_capture_dropped);

        (output, dropped)
    }

    /// Exchanges one bit using an external serial clock.
    ///
    /// Returns the outgoing bit, or None when the serial
    /// controller is not waiting for an external clock.
    pub fn clock_serial_external_bit(&mut self, incoming: bool) -> Option<bool> {
        // Preserve isolated CPU test behavior.
        #[cfg(test)]
        if self.flat_test_memory.is_some() {
            return None;
        }

        let (outgoing, completed) = self.serial.clock_external_bit(incoming)?;

        if let Some(byte) = completed {
            self.complete_serial_transfer(byte);
        }

        Some(outgoing)
    }

    /// Enables or disables APU audio sample capture.
    pub fn set_audio_enabled(&mut self, enabled: bool) {
        self.apu.set_audio_enabled(enabled);
    }

    /// Returns the number of pending stereo audio frames.
    pub fn audio_samples_available(&self) -> usize {
        self.apu.audio_samples_available()
    }

    /// Appends pending audio frames to the supplied buffer.
    pub fn drain_audio_samples(&mut self, output: &mut Vec<StereoSample>) -> usize {
        self.apu.drain_audio_samples(output)
    }

    /// Configures host speed compensation for the RTC.
    pub(crate) fn set_run_speed(&mut self, speed: RunSpeed) {
        self.rtc_pacer.set_speed(speed);
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    fn create_test_bus() -> Bus {
        let mut rom = vec![0; 32 * 1024];

        rom[0x0200] = 0xAB;
        rom[0x4000] = 0xCD;

        let cartridge = Cartridge::new(rom).unwrap();

        Bus::new(cartridge)
    }
    fn create_speed_switch_test_bus(model: Model, cgb_flag: u8) -> Bus {
        let mut rom = vec![0; 32 * 1024];

        rom[0x0143] = cgb_flag;
        rom[0x014D] = 0xE7_u8.wrapping_sub(cgb_flag);

        let cartridge = Cartridge::new(rom).unwrap();

        Bus::with_model(cartridge, model)
    }

    #[test]
    fn routes_rom_reads_to_cartridge() {
        let bus = create_test_bus();

        assert_eq!(bus.read_byte(0x0200), 0xAB);
        assert_eq!(bus.read_byte(0x4000), 0xCD);
    }

    #[test]
    fn routes_rom_writes_to_cartridge() {
        let mut bus = create_test_bus();

        bus.write_byte(0x0200, 0x42);

        assert_eq!(bus.read_byte(0x0200), 0xAB);
    }

    #[test]
    fn handles_external_cartridge_ram() {
        let mut bus = create_test_bus();

        bus.write_byte(0xA000, 0x42);

        assert_eq!(bus.read_byte(0xA000), 0xFF);
    }

    #[test]
    fn returns_ff_for_unimplemented_memory() {
        let bus = create_test_bus();

        assert_eq!(bus.read_byte(0xFEA0), 0xFF);
        assert_eq!(bus.read_byte(0xFEFF), 0xFF);
        assert_eq!(bus.read_byte(0xFF7F), 0xFF);
    }

    #[test]
    fn ignores_writes_to_unimplemented_memory() {
        let mut bus = create_test_bus();

        bus.write_byte(0xFEA0, 0x42);
        bus.write_byte(0xFEFF, 0x24);
        bus.write_byte(0xFF7F, 0xAB);

        assert_eq!(bus.read_byte(0xFEA0), 0xFF);
        assert_eq!(bus.read_byte(0xFEFF), 0xFF);
        assert_eq!(bus.read_byte(0xFF7F), 0xFF);
    }
    #[test]
    fn initializes_wram_to_zero() {
        let bus = create_test_bus();

        assert_eq!(bus.read_byte(0xC000), 0x00);
        assert_eq!(bus.read_byte(0xD000), 0x00);
        assert_eq!(bus.read_byte(0xDFFF), 0x00);
    }

    #[test]
    fn reads_and_writes_wram() {
        let mut bus = create_test_bus();

        bus.write_byte(0xC123, 0x42);

        assert_eq!(bus.read_byte(0xC123), 0x42);
    }

    #[test]
    fn handles_wram_boundaries() {
        let mut bus = create_test_bus();

        bus.write_byte(0xC000, 0x12);
        bus.write_byte(0xDFFF, 0x34);

        assert_eq!(bus.read_byte(0xC000), 0x12);
        assert_eq!(bus.read_byte(0xDFFF), 0x34);
    }

    #[test]
    fn wram_addresses_are_independent() {
        let mut bus = create_test_bus();

        bus.write_byte(0xC000, 0xAB);
        bus.write_byte(0xD000, 0xCD);

        assert_eq!(bus.read_byte(0xC000), 0xAB);
        assert_eq!(bus.read_byte(0xD000), 0xCD);
        assert_eq!(bus.read_byte(0xC001), 0x00);
    }

    #[test]
    fn overwrites_existing_wram_value() {
        let mut bus = create_test_bus();

        bus.write_byte(0xC100, 0x12);
        bus.write_byte(0xC100, 0x34);

        assert_eq!(bus.read_byte(0xC100), 0x34);
    }
    #[test]
    fn initializes_echo_ram_to_zero() {
        let bus = create_test_bus();

        assert_eq!(bus.read_byte(0xE000), 0x00);
        assert_eq!(bus.read_byte(0xFDFF), 0x00);
    }

    #[test]
    fn wram_writes_are_visible_in_echo_ram() {
        let mut bus = create_test_bus();

        bus.write_byte(0xC123, 0x42);

        assert_eq!(bus.read_byte(0xE123), 0x42);
    }

    #[test]
    fn echo_ram_writes_are_visible_in_wram() {
        let mut bus = create_test_bus();

        bus.write_byte(0xE123, 0xAB);

        assert_eq!(bus.read_byte(0xC123), 0xAB);
    }

    #[test]
    fn handles_echo_ram_boundaries() {
        let mut bus = create_test_bus();

        bus.write_byte(0xE000, 0x12);
        bus.write_byte(0xFDFF, 0x34);

        assert_eq!(bus.read_byte(0xC000), 0x12);
        assert_eq!(bus.read_byte(0xDDFF), 0x34);
    }

    #[test]
    fn echo_ram_does_not_extend_into_oam() {
        let mut bus = create_test_bus();

        // Disable LCD to permit OAM access.
        bus.write_byte(0xFF40, 0x00);

        bus.write_byte(0xDE00, 0x42);
        bus.write_byte(0xFE00, 0xAB);

        assert_eq!(bus.read_byte(0xDE00), 0x42);
        assert_eq!(bus.read_byte(0xFE00), 0xAB);
    }
    #[test]
    fn initializes_hram_to_zero() {
        let bus = create_test_bus();

        assert_eq!(bus.read_byte(0xFF80), 0x00);
        assert_eq!(bus.read_byte(0xFFC0), 0x00);
        assert_eq!(bus.read_byte(0xFFFE), 0x00);
    }

    #[test]
    fn reads_and_writes_hram() {
        let mut bus = create_test_bus();

        bus.write_byte(0xFFC0, 0x42);

        assert_eq!(bus.read_byte(0xFFC0), 0x42);
    }

    #[test]
    fn handles_hram_boundaries() {
        let mut bus = create_test_bus();

        bus.write_byte(0xFF80, 0x12);
        bus.write_byte(0xFFFE, 0x34);

        assert_eq!(bus.read_byte(0xFF80), 0x12);
        assert_eq!(bus.read_byte(0xFFFE), 0x34);
    }

    #[test]
    fn overwrites_existing_hram_value() {
        let mut bus = create_test_bus();

        bus.write_byte(0xFF90, 0x12);
        bus.write_byte(0xFF90, 0xAB);

        assert_eq!(bus.read_byte(0xFF90), 0xAB);
    }

    #[test]
    fn hram_is_independent_of_wram() {
        let mut bus = create_test_bus();

        bus.write_byte(0xC000, 0x12);
        bus.write_byte(0xFF80, 0x34);

        assert_eq!(bus.read_byte(0xC000), 0x12);
        assert_eq!(bus.read_byte(0xE000), 0x12);
        assert_eq!(bus.read_byte(0xFF80), 0x34);
    }

    #[test]
    fn hram_does_not_overlap_adjacent_regions() {
        let mut bus = create_test_bus();

        bus.write_byte(0xFF80, 0x12);
        bus.write_byte(0xFFFE, 0x34);

        bus.write_byte(0xFF7F, 0xAB);
        bus.write_byte(0xFFFF, 0xCD);

        assert_eq!(bus.read_byte(0xFF80), 0x12);
        assert_eq!(bus.read_byte(0xFFFE), 0x34);
        assert_eq!(bus.read_byte(0xFF7F), 0xFF);
        assert_eq!(bus.read_byte(0xFFFF), 0xCD);
    }
    #[test]
    fn initializes_interrupt_enable_to_zero() {
        let bus = create_test_bus();

        assert_eq!(bus.read_byte(0xFFFF), 0x00);
    }

    #[test]
    fn initializes_interrupt_flags() {
        let bus = create_test_bus();

        assert_eq!(bus.read_byte(0xFF0F), 0xE0);
    }

    #[test]
    fn reads_and_writes_interrupt_enable() {
        let mut bus = create_test_bus();

        bus.write_byte(0xFFFF, 0xAB);

        assert_eq!(bus.read_byte(0xFFFF), 0xAB);
    }

    #[test]
    fn reads_and_writes_interrupt_flags() {
        let mut bus = create_test_bus();

        bus.write_byte(0xFF0F, 0x05);

        assert_eq!(bus.read_byte(0xFF0F), 0xE5);
    }

    #[test]
    fn interrupt_flags_upper_bits_read_as_one() {
        let mut bus = create_test_bus();

        bus.write_byte(0xFF0F, 0x00);
        assert_eq!(bus.read_byte(0xFF0F), 0xE0);

        bus.write_byte(0xFF0F, 0xFF);
        assert_eq!(bus.read_byte(0xFF0F), 0xFF);
    }

    #[test]
    fn detects_pending_interrupts() {
        let mut bus = create_test_bus();

        bus.write_byte(0xFFFF, 0x05);
        bus.write_byte(0xFF0F, 0x07);

        assert_eq!(bus.pending_interrupts(), 0x05);
    }

    #[test]
    fn disabled_interrupts_are_not_pending() {
        let mut bus = create_test_bus();

        bus.write_byte(0xFFFF, 0x01);
        bus.write_byte(0xFF0F, 0x04);

        assert_eq!(bus.pending_interrupts(), 0x00);
    }

    #[test]
    fn pending_interrupts_ignore_unused_bits() {
        let mut bus = create_test_bus();

        bus.write_byte(0xFFFF, 0xE0);
        bus.write_byte(0xFF0F, 0xFF);

        assert_eq!(bus.pending_interrupts(), 0x00);
    }
    #[test]
    fn reads_little_endian_word() {
        let mut bus = create_test_bus();

        bus.write_byte(0xC000, 0x34);
        bus.write_byte(0xC001, 0x12);

        assert_eq!(bus.read_word(0xC000), 0x1234);
    }

    #[test]
    fn writes_little_endian_word() {
        let mut bus = create_test_bus();

        bus.write_word(0xC000, 0x1234);

        assert_eq!(bus.read_byte(0xC000), 0x34);
        assert_eq!(bus.read_byte(0xC001), 0x12);
    }

    #[test]
    fn reads_back_written_word() {
        let mut bus = create_test_bus();

        bus.write_word(0xC100, 0xABCD);

        assert_eq!(bus.read_word(0xC100), 0xABCD);
    }

    #[test]
    fn reads_word_from_cartridge() {
        let mut rom = vec![0; 32 * 1024];

        rom[0x0102] = 0x6E;
        rom[0x0103] = 0x01;

        let cartridge = Cartridge::new(rom).unwrap();
        let bus = Bus::new(cartridge);

        assert_eq!(bus.read_word(0x0102), 0x016E);
    }

    #[test]
    fn word_access_crosses_memory_regions() {
        let mut bus = create_test_bus();

        bus.write_word(0xFFFE, 0x1234);

        assert_eq!(bus.read_byte(0xFFFE), 0x34);
        assert_eq!(bus.read_byte(0xFFFF), 0x12);
        assert_eq!(bus.read_word(0xFFFE), 0x1234);
    }

    #[test]
    fn word_read_wraps_address_space() {
        let mut rom = vec![0; 32 * 1024];

        rom[0x0000] = 0xAB;

        let cartridge = Cartridge::new(rom).unwrap();
        let mut bus = Bus::new(cartridge);

        bus.write_byte(0xFFFF, 0xCD);

        assert_eq!(bus.read_word(0xFFFF), 0xABCD);
    }

    #[test]
    fn word_write_wraps_address_space() {
        let mut bus = create_test_bus();

        let original_rom_byte = bus.read_byte(0x0000);

        bus.write_word(0xFFFF, 0xABCD);

        assert_eq!(bus.read_byte(0xFFFF), 0xCD);
        assert_eq!(bus.read_byte(0x0000), original_rom_byte);
    }

    #[test]
    fn word_access_respects_echo_ram() {
        let mut bus = create_test_bus();

        bus.write_word(0xC123, 0xBEEF);

        assert_eq!(bus.read_word(0xE123), 0xBEEF);

        bus.write_word(0xE123, 0xCAFE);

        assert_eq!(bus.read_word(0xC123), 0xCAFE);
    }
    #[test]
    fn requests_and_acknowledges_interrupts() {
        let mut rom = vec![0; 32 * 1024];
        rom[0x014D] = 0xE7;

        let cartridge = crate::cartridge::Cartridge::new(rom).unwrap();
        let mut bus = Bus::new(cartridge);

        bus.write_byte(0xFFFF, 0x1F);
        bus.write_byte(0xFF0F, 0x00);

        bus.request_interrupt(0xE5);

        assert_eq!(bus.read_byte(0xFF0F), 0xE5);
        assert_eq!(bus.pending_interrupts(), 0x05);

        bus.acknowledge_interrupt(0x04);

        assert_eq!(bus.read_byte(0xFF0F), 0xE1);
        assert_eq!(bus.pending_interrupts(), 0x01);

        bus.acknowledge_interrupt(0x01);

        assert_eq!(bus.read_byte(0xFF0F), 0xE0);
        assert_eq!(bus.pending_interrupts(), 0x00);
        assert_eq!(bus.read_byte(0xFFFF), 0x1F);
    }
    #[test]
    fn supports_isolated_flat_memory_for_cpu_tests() {
        let mut bus = create_test_bus();

        bus.enable_flat_test_memory();

        let cases = [
            (0x0000, 0x12),
            (0x2000, 0x34),
            (0x8000, 0x56),
            (0xC000, 0x78),
            (0xE000, 0x9A),
            (0xFE00, 0xBC),
            (0xFF0F, 0xDE),
            (0xFFFF, 0xFF),
        ];

        for (address, value) in cases {
            bus.write_byte(address, value);
        }

        for (address, value) in cases {
            assert_eq!(bus.read_byte(address), value, "Address {address:04X}");
        }

        // WRAM and echo RAM are independent in flat mode.
        assert_eq!(bus.read_byte(0xC000), 0x78);
        assert_eq!(bus.read_byte(0xE000), 0x9A);

        // Interrupt registers behave like ordinary memory.
        assert_eq!(bus.pending_interrupts(), 0);

        // Clear flat memory for another test case.
        bus.enable_flat_test_memory();

        for (address, _) in cases {
            assert_eq!(bus.read_byte(address), 0);
        }
    }
    #[test]
    fn advances_hardware_clock_only_when_requested() {
        let mut bus = create_test_bus();

        assert_eq!(bus.clock().total_dots(), 0);
        assert_eq!(bus.clock().total_cpu_t_cycles(), 0);

        // Ordinary memory inspection does not advance time.
        bus.write_byte(0xC000, 0x42);
        assert_eq!(bus.read_byte(0xC000), 0x42);

        assert_eq!(bus.clock().total_dots(), 0);

        // Explicit clock advancement.
        bus.advance_cpu_cycles(4);
        bus.advance_cpu_cycles(12);

        assert_eq!(bus.clock().total_cpu_t_cycles(), 16);
        assert_eq!(bus.clock().total_machine_cycles(), 4);
        assert_eq!(bus.clock().total_dots(), 16);
    }
    #[test]
    fn exposes_post_boot_lcd_registers() {
        let bus = create_test_bus();

        assert_eq!(bus.read_byte(0xFF40), 0x91);
        assert_eq!(bus.read_byte(0xFF44), 0);
        assert!(bus.ppu().lcd_enabled());
    }

    #[test]
    fn advances_ppu_with_hardware_clock() {
        let mut bus = create_test_bus();

        bus.advance_cpu_cycles(456);

        assert_eq!(bus.clock().total_dots(), 456);

        assert_eq!(bus.ppu().scanline(), 1);
        assert_eq!(bus.ppu().ly(), 1);
        assert_eq!(bus.ppu().dot(), 0);

        assert_eq!(bus.read_byte(0xFF44), 1);
    }

    #[test]
    fn lcd_scanline_register_is_read_only() {
        let mut bus = create_test_bus();

        bus.advance_cpu_cycles(456 * 5);

        assert_eq!(bus.read_byte(0xFF44), 5);

        bus.write_byte(0xFF44, 0x91);

        assert_eq!(bus.read_byte(0xFF44), 5);
    }

    #[test]
    fn disabling_lcd_does_not_stop_hardware_clock() {
        let mut bus = create_test_bus();

        bus.advance_cpu_cycles(456);

        bus.write_byte(0xFF40, 0x11);

        assert!(!bus.ppu().lcd_enabled());
        assert_eq!(bus.read_byte(0xFF44), 0);

        bus.advance_cpu_cycles(456);

        assert_eq!(bus.clock().total_dots(), 912);
        assert_eq!(bus.ppu().ly(), 0);
        assert_eq!(bus.ppu().dot(), 0);

        bus.write_byte(0xFF40, 0x91);

        bus.advance_cpu_cycles(456);

        assert!(bus.ppu().lcd_enabled());
        assert_eq!(bus.ppu().ly(), 1);
        assert_eq!(bus.clock().total_dots(), 1368);
    }

    #[test]
    fn requests_vblank_interrupt_at_correct_boundary() {
        let mut bus = create_test_bus();

        bus.advance_cpu_cycles(456 * 144 - 4);

        assert_eq!(bus.read_byte(0xFF0F) & 0x01, 0);

        bus.advance_cpu_cycles(4);

        assert_eq!(bus.ppu().ly(), 144);
        assert_eq!(bus.read_byte(0xFF0F) & 0x01, 1);

        // Clear the VBlank interrupt request.
        bus.write_byte(0xFF0F, 0);

        // Remaining in VBlank must not repeatedly request it.
        bus.advance_cpu_cycles(456);

        assert_eq!(bus.read_byte(0xFF0F) & 0x01, 0);

        // Enter the next frame's VBlank period.
        bus.advance_cpu_cycles(crate::ppu::DOTS_PER_FRAME - 456);

        assert_eq!(bus.ppu().ly(), 144);
        assert_eq!(bus.read_byte(0xFF0F) & 0x01, 1);
    }
    #[test]
    fn routes_lcd_configuration_registers() {
        let mut bus = create_test_bus();

        let cases = [
            (0xFF42, 0x00, 0x12), // SCY
            (0xFF43, 0x00, 0x34), // SCX
            (0xFF45, 0x00, 0x56), // LYC
            (0xFF47, 0xFC, 0xE4), // BGP
            (0xFF48, 0xFF, 0xA5), // OBP0
            (0xFF49, 0xFF, 0x5A), // OBP1
            (0xFF4A, 0x00, 0x78), // WY
            (0xFF4B, 0x00, 0x9A), // WX
        ];

        for (address, initial, value) in cases {
            assert_eq!(bus.read_byte(address), initial);

            bus.write_byte(address, value);

            assert_eq!(bus.read_byte(address), value);
        }

        // DMA is handled independently of LCD registers.
        assert_eq!(bus.read_byte(0xFF46), 0xFF);

        bus.write_byte(0xFF46, 0xC0);

        assert_eq!(bus.read_byte(0xFF46), 0xC0);
        assert!(bus.oam_dma_active());
    }

    #[test]
    fn requests_stat_interrupt_from_register_write() {
        let mut bus = create_test_bus();

        // Initial LY and LYC both equal zero.
        assert_eq!(bus.read_byte(0xFF0F) & 0x02, 0);

        // Enable LYC coincidence interrupts.
        bus.write_byte(0xFF41, 0x40);

        assert_eq!(bus.read_byte(0xFF0F) & 0x02, 0x02);

        // The interrupt is requested even though IE is disabled.
        assert_eq!(bus.pending_interrupts(), 0);

        // Acknowledge the request.
        bus.write_byte(0xFF0F, 0);

        // Same configuration: no new rising edge.
        bus.write_byte(0xFF41, 0x40);

        assert_eq!(bus.read_byte(0xFF0F) & 0x02, 0);

        // Break and restore coincidence.
        bus.write_byte(0xFF45, 1);
        bus.write_byte(0xFF45, 0);

        assert_eq!(bus.read_byte(0xFF0F) & 0x02, 0x02);
    }

    #[test]
    fn requests_stat_interrupt_from_timing_transition() {
        let mut bus = create_test_bus();

        // Enable HBlank interrupts.
        bus.write_byte(0xFF41, 0x08);

        bus.advance_cpu_cycles(248);

        assert_eq!(bus.read_byte(0xFF0F) & 0x02, 0);

        // Enter HBlank.
        bus.advance_cpu_cycles(4);

        assert_eq!(bus.read_byte(0xFF0F) & 0x02, 0x02);

        // Clear IF while the signal is still high.
        bus.write_byte(0xFF0F, 0);

        bus.advance_cpu_cycles(100);

        assert_eq!(bus.read_byte(0xFF0F) & 0x02, 0);

        // Enter the following scanline's HBlank.
        bus.advance_cpu_cycles(104 + 252);

        assert_eq!(bus.read_byte(0xFF0F) & 0x02, 0x02);
    }

    #[test]
    fn requests_vblank_and_stat_interrupts_together() {
        let mut bus = create_test_bus();

        // Enable VBlank-mode STAT interrupts.
        bus.write_byte(0xFF41, 0x10);

        bus.advance_cpu_cycles(456 * 144);

        // Both independent interrupt flags must be requested.
        assert_eq!(bus.read_byte(0xFF0F) & 0x03, 0x03);

        // Clear both requests.
        bus.write_byte(0xFF0F, 0);

        bus.advance_cpu_cycles(456);

        // Neither should repeatedly trigger during VBlank.
        assert_eq!(bus.read_byte(0xFF0F) & 0x03, 0);
    }
    #[test]
    fn routes_timer_registers() {
        let mut bus = create_test_bus();

        assert_eq!(bus.read_byte(0xFF04), 0x00);
        assert_eq!(bus.read_byte(0xFF05), 0x00);
        assert_eq!(bus.read_byte(0xFF06), 0x00);
        assert_eq!(bus.read_byte(0xFF07), 0xF8);

        bus.write_byte(0xFF05, 0x42);
        bus.write_byte(0xFF06, 0x77);
        bus.write_byte(0xFF07, 0xFF);

        assert_eq!(bus.read_byte(0xFF05), 0x42);
        assert_eq!(bus.read_byte(0xFF06), 0x77);

        // Only bits 0 through 2 are writable.
        assert_eq!(bus.read_byte(0xFF07), 0xFF);

        bus.write_byte(0xFF07, 0x00);

        assert_eq!(bus.read_byte(0xFF07), 0xF8);

        bus.advance_cpu_cycles(256);

        assert_eq!(bus.read_byte(0xFF04), 1);

        bus.write_byte(0xFF04, 0xFF);

        assert_eq!(bus.read_byte(0xFF04), 0);
    }

    #[test]
    fn timer_advances_when_lcd_is_disabled() {
        let mut bus = create_test_bus();

        bus.write_byte(0xFF40, 0x00);
        bus.write_byte(0xFF07, 0x05);

        bus.advance_cpu_cycles(256);

        assert_eq!(bus.clock().total_dots(), 256);

        assert!(!bus.ppu().lcd_enabled());
        assert_eq!(bus.ppu().ly(), 0);

        assert_eq!(bus.timer().div(), 1);
        assert_eq!(bus.timer().tima(), 16);
    }

    #[test]
    fn timer_interrupt_is_requested_after_reload_delay() {
        let mut bus = create_test_bus();

        bus.write_byte(0xFF05, 0xFF);
        bus.write_byte(0xFF06, 0x42);
        bus.write_byte(0xFF07, 0x05);

        bus.advance_cpu_cycles(16);

        assert_eq!(bus.read_byte(0xFF05), 0);
        assert_eq!(bus.read_byte(0xFF0F) & 0x04, 0);

        bus.advance_cpu_cycles(4);

        assert_eq!(bus.read_byte(0xFF05), 0x42);
        assert_eq!(bus.read_byte(0xFF0F) & 0x04, 0x04);

        // IF is set independently of interrupt enable.
        assert_eq!(bus.pending_interrupts(), 0);

        bus.write_byte(0xFFFF, 0x04);

        assert_eq!(bus.pending_interrupts(), 0x04);

        bus.write_byte(0xFF0F, 0);

        bus.advance_cpu_cycles(12);

        assert_eq!(bus.read_byte(0xFF05), 0x43);
        assert_eq!(bus.read_byte(0xFF0F) & 0x04, 0);
    }

    #[test]
    fn bus_preserves_model_specific_timer_behavior() {
        let dmg_cartridge = Cartridge::new(vec![0; 32 * 1024]).unwrap();

        let cgb_cartridge = Cartridge::new(vec![0; 32 * 1024]).unwrap();

        let mut dmg = Bus::with_model(dmg_cartridge, Model::Dmg);

        let mut cgb = Bus::with_model(cgb_cartridge, Model::Cgb);

        dmg.write_byte(0xFF07, 0x05);
        cgb.write_byte(0xFF07, 0x05);

        dmg.advance_cpu_cycles(8);
        cgb.advance_cpu_cycles(8);

        dmg.write_byte(0xFF07, 0x01);
        cgb.write_byte(0xFF07, 0x01);

        assert_eq!(dmg.read_byte(0xFF05), 1);
        assert_eq!(cgb.read_byte(0xFF05), 0);
    }

    #[test]
    fn key1_initializes_to_normal_speed() {
        let bus = create_speed_switch_test_bus(Model::Cgb, 0xC0);

        assert!(bus.cgb_features_enabled());
        assert_eq!(bus.cpu_speed(), CpuSpeed::Normal);
        assert!(!bus.speed_switch_armed());

        assert_eq!(bus.read_byte(0xFF4D), 0x7E);
    }
    #[test]
    fn key1_only_allows_writing_prepare_bit() {
        let mut bus = create_speed_switch_test_bus(Model::Cgb, 0xC0);

        bus.write_byte(0xFF4D, 0x80);

        assert_eq!(bus.read_byte(0xFF4D), 0x7E);
        assert_eq!(bus.cpu_speed(), CpuSpeed::Normal);

        bus.write_byte(0xFF4D, 0xFF);

        assert_eq!(bus.read_byte(0xFF4D), 0x7F);
        assert!(bus.speed_switch_armed());
        assert_eq!(bus.cpu_speed(), CpuSpeed::Normal);

        bus.write_byte(0xFF4D, 0x00);

        assert_eq!(bus.read_byte(0xFF4D), 0x7E);
        assert!(!bus.speed_switch_armed());
    }
    #[test]
    fn switches_between_normal_and_double_speed() {
        let mut bus = create_speed_switch_test_bus(Model::Cgb, 0xC0);

        bus.write_byte(0xFF4D, 0x01);

        assert!(bus.complete_stop());
        assert_eq!(bus.cpu_speed(), CpuSpeed::Double);
        assert_eq!(bus.read_byte(0xFF4D), 0xFE);
        assert!(!bus.speed_switch_armed());

        bus.write_byte(0xFF4D, 0x01);

        assert_eq!(bus.read_byte(0xFF4D), 0xFF);

        assert!(bus.complete_stop());
        assert_eq!(bus.cpu_speed(), CpuSpeed::Normal);
        assert_eq!(bus.read_byte(0xFF4D), 0x7E);
        assert!(!bus.speed_switch_armed());
    }
    #[test]
    fn key1_is_unavailable_outside_cgb_mode() {
        let cases = [(Model::Dmg, 0x00), (Model::Dmg, 0x80), (Model::Cgb, 0x00)];

        for (model, cgb_flag) in cases {
            let mut bus = create_speed_switch_test_bus(model, cgb_flag);

            assert!(!bus.cgb_features_enabled());
            assert_eq!(bus.read_byte(0xFF4D), 0xFF);

            bus.write_byte(0xFF4D, 0x01);

            assert!(!bus.speed_switch_armed());
            assert!(!bus.complete_stop());
            assert_eq!(bus.cpu_speed(), CpuSpeed::Normal);
            assert_eq!(bus.read_byte(0xFF4D), 0xFF);
        }
    }
    #[test]
    fn double_speed_advances_fewer_ppu_dots() {
        let mut bus = create_speed_switch_test_bus(Model::Cgb, 0xC0);

        bus.advance_cpu_cycles(16);

        assert_eq!(bus.clock().total_cpu_t_cycles(), 16);
        assert_eq!(bus.clock().total_dots(), 16);

        bus.write_byte(0xFF4D, 0x01);
        assert!(bus.complete_stop());

        bus.advance_cpu_cycles(16);

        assert_eq!(bus.clock().total_cpu_t_cycles(), 32);
        assert_eq!(bus.clock().total_dots(), 24);

        bus.write_byte(0xFF4D, 0x01);
        assert!(bus.complete_stop());

        bus.advance_cpu_cycles(16);

        assert_eq!(bus.clock().total_cpu_t_cycles(), 48);
        assert_eq!(bus.clock().total_dots(), 40);
    }
    #[test]
    fn speed_switch_resets_divider_and_preserves_timer_rate() {
        let mut bus = create_speed_switch_test_bus(Model::Cgb, 0xC0);

        bus.write_byte(0xFF07, 0x00);

        bus.advance_cpu_cycles(256);

        assert_eq!(bus.read_byte(0xFF04), 1);

        bus.write_byte(0xFF4D, 0x01);
        assert!(bus.complete_stop());

        assert_eq!(bus.read_byte(0xFF04), 0);

        bus.write_byte(0xFF05, 0x00);
        bus.write_byte(0xFF07, 0x05);

        let initial_dots = bus.clock().total_dots();

        bus.advance_cpu_cycles(16);

        assert_eq!(bus.read_byte(0xFF05), 1);

        assert_eq!(bus.clock().total_dots() - initial_dots, 8);

        bus.advance_cpu_cycles(16);

        assert_eq!(bus.read_byte(0xFF05), 2);

        assert_eq!(bus.clock().total_dots() - initial_dots, 16);
    }
    #[test]
    fn initializes_video_memory_to_zero() {
        let bus = create_speed_switch_test_bus(Model::Cgb, 0xC0);

        let bank_zero = bus.ppu().vram_bank(0).unwrap();
        let bank_one = bus.ppu().vram_bank(1).unwrap();

        assert_eq!(bank_zero.len(), 8192);
        assert_eq!(bank_one.len(), 8192);
        assert_eq!(bus.ppu().oam_bytes().len(), 160);

        assert!(bank_zero.iter().all(|&byte| byte == 0));
        assert!(bank_one.iter().all(|&byte| byte == 0));
        assert!(bus.ppu().oam_bytes().iter().all(|&byte| byte == 0));

        assert!(bus.ppu().vram_bank(2).is_none());

        assert_eq!(bus.read_byte(0xFF4F), 0xFE);
        assert_eq!(bus.ppu().selected_vram_bank(), 0);
    }
    #[test]
    fn reads_and_writes_vram_boundaries() {
        let mut bus = create_speed_switch_test_bus(Model::Cgb, 0xC0);

        bus.write_byte(0xFF40, 0x00);

        bus.write_byte(0x8000, 0x12);
        bus.write_byte(0x97FF, 0x34);
        bus.write_byte(0x9800, 0x56);
        bus.write_byte(0x9FFF, 0x78);

        assert_eq!(bus.read_byte(0x8000), 0x12);
        assert_eq!(bus.read_byte(0x97FF), 0x34);
        assert_eq!(bus.read_byte(0x9800), 0x56);
        assert_eq!(bus.read_byte(0x9FFF), 0x78);
    }
    #[test]
    fn preserves_independent_vram_banks() {
        let mut bus = create_speed_switch_test_bus(Model::Cgb, 0xC0);

        bus.write_byte(0xFF40, 0x00);

        // Bank zero.
        bus.write_byte(0xFF4F, 0x00);
        bus.write_byte(0x8000, 0x12);
        bus.write_byte(0x9FFF, 0x34);

        // Bank one.
        bus.write_byte(0xFF4F, 0x01);

        assert_eq!(bus.read_byte(0xFF4F), 0xFF);
        assert_eq!(bus.read_byte(0x8000), 0x00);

        bus.write_byte(0x8000, 0x56);
        bus.write_byte(0x9FFF, 0x78);

        // Return to bank zero.
        bus.write_byte(0xFF4F, 0x00);

        assert_eq!(bus.read_byte(0xFF4F), 0xFE);
        assert_eq!(bus.read_byte(0x8000), 0x12);
        assert_eq!(bus.read_byte(0x9FFF), 0x34);

        // Inspect bank one without switching CPU banks.
        let bank_one = bus.ppu().vram_bank(1).unwrap();

        assert_eq!(bank_one[0], 0x56);
        assert_eq!(bank_one[8191], 0x78);

        assert_eq!(bus.ppu().selected_vram_bank(), 0);
    }
    #[test]
    fn vbk_only_uses_bit_zero() {
        let mut bus = create_speed_switch_test_bus(Model::Cgb, 0xC0);

        bus.write_byte(0xFF4F, 0xFE);

        assert_eq!(bus.read_byte(0xFF4F), 0xFE);
        assert_eq!(bus.ppu().selected_vram_bank(), 0);

        bus.write_byte(0xFF4F, 0xFF);

        assert_eq!(bus.read_byte(0xFF4F), 0xFF);
        assert_eq!(bus.ppu().selected_vram_bank(), 1);

        bus.write_byte(0xFF4F, 0x80);

        assert_eq!(bus.read_byte(0xFF4F), 0xFE);
        assert_eq!(bus.ppu().selected_vram_bank(), 0);
    }
    #[test]
    fn dmg_mode_cannot_select_second_vram_bank() {
        let cases = [
            (Model::Dmg, 0x00, 0xFF),
            (Model::Dmg, 0x80, 0xFF),
            (Model::Cgb, 0x00, 0xFE),
        ];

        for (model, cgb_flag, expected_vbk) in cases {
            let mut bus = create_speed_switch_test_bus(model, cgb_flag);

            bus.write_byte(0xFF40, 0x00);

            bus.write_byte(0x8000, 0x42);
            bus.write_byte(0xFF4F, 0x01);

            assert_eq!(bus.read_byte(0xFF4F), expected_vbk);
            assert_eq!(bus.ppu().selected_vram_bank(), 0);
            assert_eq!(bus.read_byte(0x8000), 0x42);

            assert_eq!(bus.ppu().vram_bank(1).unwrap()[0], 0x00);
        }
    }
    #[test]
    fn vram_access_follows_ppu_modes() {
        let mut bus = create_speed_switch_test_bus(Model::Cgb, 0xC0);

        // Initial mode: OAM scan.
        assert_eq!(bus.read_byte(0xFF41) & 0b11, 2);

        bus.write_byte(0x8000, 0x12);

        assert!(bus.ppu().cpu_can_access_vram());
        assert_eq!(bus.read_byte(0x8000), 0x12);

        // Enter Mode 3.
        bus.advance_cpu_cycles(80);

        assert_eq!(bus.read_byte(0xFF41) & 0b11, 3);
        assert!(!bus.ppu().cpu_can_access_vram());

        bus.write_byte(0x8000, 0x99);

        assert_eq!(bus.read_byte(0x8000), 0xFF);

        // Underlying memory remains unchanged.
        assert_eq!(bus.ppu().vram_bank(0).unwrap()[0], 0x12);

        // Enter HBlank.
        bus.advance_cpu_cycles(172);

        assert_eq!(bus.read_byte(0xFF41) & 0b11, 0);
        assert!(bus.ppu().cpu_can_access_vram());
        assert_eq!(bus.read_byte(0x8000), 0x12);

        bus.write_byte(0x8000, 0x34);

        // Enter VBlank.
        bus.advance_cpu_cycles(456 * 144 - 252);

        assert_eq!(bus.read_byte(0xFF41) & 0b11, 1);
        assert!(bus.ppu().cpu_can_access_vram());

        assert_eq!(bus.read_byte(0x8000), 0x34);

        bus.write_byte(0x8000, 0x56);

        assert_eq!(bus.read_byte(0x8000), 0x56);
    }
    #[test]
    fn reads_and_writes_oam_boundaries() {
        let mut bus = create_speed_switch_test_bus(Model::Cgb, 0xC0);

        bus.write_byte(0xFF40, 0x00);

        bus.write_byte(0xFE00, 0x12);
        bus.write_byte(0xFE01, 0x34);
        bus.write_byte(0xFE9F, 0x56);

        assert_eq!(bus.read_byte(0xFE00), 0x12);
        assert_eq!(bus.read_byte(0xFE01), 0x34);
        assert_eq!(bus.read_byte(0xFE9F), 0x56);

        bus.write_byte(0xFEA0, 0x99);

        assert_eq!(bus.read_byte(0xFEA0), 0xFF);
        assert_eq!(bus.ppu().oam_bytes()[159], 0x56);
    }
    #[test]
    fn oam_access_follows_ppu_modes() {
        let mut bus = create_speed_switch_test_bus(Model::Cgb, 0xC0);

        // Mode 2: OAM access blocked.
        assert_eq!(bus.read_byte(0xFF41) & 0b11, 2);
        assert!(!bus.ppu().cpu_can_access_oam());

        bus.write_byte(0xFE00, 0x12);

        assert_eq!(bus.read_byte(0xFE00), 0xFF);
        assert_eq!(bus.ppu().oam_bytes()[0], 0x00);

        // Mode 3: OAM access remains blocked.
        bus.advance_cpu_cycles(80);

        assert_eq!(bus.read_byte(0xFF41) & 0b11, 3);
        assert!(!bus.ppu().cpu_can_access_oam());

        bus.write_byte(0xFE00, 0x34);

        assert_eq!(bus.read_byte(0xFE00), 0xFF);
        assert_eq!(bus.ppu().oam_bytes()[0], 0x00);

        // HBlank: OAM access allowed.
        bus.advance_cpu_cycles(172);

        assert_eq!(bus.read_byte(0xFF41) & 0b11, 0);
        assert!(bus.ppu().cpu_can_access_oam());

        bus.write_byte(0xFE00, 0x56);

        assert_eq!(bus.read_byte(0xFE00), 0x56);

        // VBlank: OAM access allowed.
        bus.advance_cpu_cycles(456 * 144 - 252);

        assert_eq!(bus.read_byte(0xFF41) & 0b11, 1);
        assert!(bus.ppu().cpu_can_access_oam());

        bus.write_byte(0xFE00, 0x78);

        assert_eq!(bus.read_byte(0xFE00), 0x78);
    }
    #[test]
    fn disabling_lcd_unlocks_video_memory_without_clearing_it() {
        let mut bus = create_speed_switch_test_bus(Model::Cgb, 0xC0);

        // Enter Mode 3.
        bus.advance_cpu_cycles(80);

        assert!(!bus.ppu().cpu_can_access_vram());
        assert!(!bus.ppu().cpu_can_access_oam());

        // Disable LCD.
        bus.write_byte(0xFF40, 0x00);

        assert!(bus.ppu().cpu_can_access_vram());
        assert!(bus.ppu().cpu_can_access_oam());

        bus.write_byte(0x8000, 0x42);
        bus.write_byte(0xFE00, 0x56);

        // Re-enable LCD.
        bus.write_byte(0xFF40, 0x91);

        assert!(bus.ppu().lcd_enabled());

        assert_eq!(bus.ppu().vram_bank(0).unwrap()[0], 0x42);
        assert_eq!(bus.ppu().oam_bytes()[0], 0x56);

        // Disable LCD again.
        bus.write_byte(0xFF40, 0x00);

        assert_eq!(bus.read_byte(0x8000), 0x42);
        assert_eq!(bus.read_byte(0xFE00), 0x56);
    }
    #[test]
    fn vbk_remains_accessible_during_drawing() {
        let mut bus = create_speed_switch_test_bus(Model::Cgb, 0xC0);

        bus.advance_cpu_cycles(80);

        assert_eq!(bus.read_byte(0xFF41) & 0b11, 3);

        bus.write_byte(0xFF4F, 0x01);

        assert_eq!(bus.read_byte(0xFF4F), 0xFF);
        assert_eq!(bus.ppu().selected_vram_bank(), 1);

        bus.write_byte(0x8000, 0x42);

        assert_eq!(bus.read_byte(0x8000), 0xFF);
        assert_eq!(bus.ppu().vram_bank(1).unwrap()[0], 0x00);
    }
    #[test]
    fn routes_cgb_palette_registers() {
        let mut bus = create_speed_switch_test_bus(Model::Cgb, 0xC0);

        bus.write_byte(0xFF40, 0x00);

        bus.write_byte(0xFF68, 0x80);
        bus.write_byte(0xFF69, 0x1F);
        bus.write_byte(0xFF69, 0x00);

        assert_eq!(bus.read_byte(0xFF68), 0xC2);

        bus.write_byte(0xFF68, 0x00);

        assert_eq!(bus.read_byte(0xFF69), 0x1F);

        bus.write_byte(0xFF68, 0x01);

        assert_eq!(bus.read_byte(0xFF69), 0x00);
    }
    #[test]
    fn cgb_palette_data_is_blocked_during_mode_three() {
        let mut bus = create_speed_switch_test_bus(Model::Cgb, 0xC0);

        // Store palette data during Mode 2.
        bus.write_byte(0xFF68, 0x00);
        bus.write_byte(0xFF69, 0x42);

        assert_eq!(bus.read_byte(0xFF69), 0x42);

        // Enter Mode 3.
        bus.advance_cpu_cycles(80);

        assert_eq!(bus.read_byte(0xFF41) & 0x03, 3);
        assert_eq!(bus.read_byte(0xFF69), 0xFF);

        bus.write_byte(0xFF68, 0x80);
        bus.write_byte(0xFF69, 0x99);

        // Even the blocked write increments the index.
        assert_eq!(bus.read_byte(0xFF68), 0xC1);

        // Enter HBlank.
        bus.advance_cpu_cycles(172);

        bus.write_byte(0xFF68, 0x00);

        // Original palette data remains intact.
        assert_eq!(bus.read_byte(0xFF69), 0x42);
    }
    #[test]
    fn dmg_cannot_access_cgb_palette_memory() {
        let mut bus = create_speed_switch_test_bus(Model::Dmg, 0x00);

        for address in 0xFF68..=0xFF6B {
            bus.write_byte(address, 0x42);

            assert_eq!(bus.read_byte(address), 0xFF);
        }
    }

    #[test]
    fn routes_joypad_register() {
        let mut bus = create_test_bus();

        assert_eq!(bus.read_byte(0xFF00), 0xCF);

        bus.write_byte(0xFF00, 0x30);
        assert_eq!(bus.read_byte(0xFF00), 0xFF);

        bus.write_byte(0xFF00, 0x10);
        assert_eq!(bus.read_byte(0xFF00), 0xDF);
    }

    #[test]
    fn joypad_requests_interrupt_without_enable() {
        use crate::joypad::Button;

        let mut bus = create_test_bus();
        let mut buttons = Buttons::default();

        bus.write_byte(0xFF00, 0x10);

        buttons.set(Button::Start, true);

        assert!(bus.set_buttons(buttons));

        assert_eq!(bus.read_byte(0xFF00), 0xD7);
        assert_eq!(bus.read_byte(0xFF0F), 0xF0);

        // IF is set even though IE is disabled.
        assert_eq!(bus.pending_interrupts(), 0);

        bus.write_byte(0xFFFF, 0x10);

        assert_eq!(bus.pending_interrupts(), 0x10);
    }

    #[test]
    fn held_joypad_button_does_not_retrigger_interrupt() {
        use crate::joypad::Button;

        let mut bus = create_test_bus();
        let mut buttons = Buttons::default();

        bus.write_byte(0xFF00, 0x10);

        buttons.set(Button::A, true);

        assert!(bus.set_buttons(buttons));

        // Acknowledge the interrupt while A remains pressed.
        bus.acknowledge_interrupt(0x10);

        assert!(!bus.set_buttons(buttons));
        assert_eq!(bus.read_byte(0xFF0F) & 0x10, 0);

        // Release A.
        buttons.set(Button::A, false);

        assert!(!bus.set_buttons(buttons));

        // Press A again.
        buttons.set(Button::A, true);

        assert!(bus.set_buttons(buttons));
        assert_eq!(bus.read_byte(0xFF0F) & 0x10, 0x10);
    }

    #[test]
    fn joypad_selection_write_can_request_interrupt() {
        use crate::joypad::Button;

        let mut bus = create_test_bus();
        let mut buttons = Buttons::default();

        // Select only direction buttons.
        bus.write_byte(0xFF00, 0x20);

        buttons.set(Button::Start, true);

        assert!(!bus.set_buttons(buttons));

        // Select action buttons while Start is held.
        bus.write_byte(0xFF00, 0x10);

        assert_eq!(bus.read_byte(0xFF00), 0xD7);
        assert_eq!(bus.read_byte(0xFF0F) & 0x10, 0x10);
    }

    #[test]
    fn joypad_preserves_other_interrupts_and_clock() {
        use crate::joypad::Button;

        let mut bus = create_test_bus();
        let mut buttons = Buttons::default();

        bus.request_interrupt(0x05);

        bus.write_byte(0xFF00, 0x10);

        buttons.set(Button::A, true);
        bus.set_buttons(buttons);

        // VBlank, timer, and joypad remain requested.
        assert_eq!(bus.read_byte(0xFF0F), 0xF5);

        assert_eq!(bus.clock().total_dots(), 0);
        assert_eq!(bus.clock().total_cpu_t_cycles(), 0);
    }

    #[test]
    fn flat_test_memory_bypasses_joypad_hardware() {
        use crate::joypad::Button;

        let mut bus = create_test_bus();

        bus.enable_flat_test_memory();

        bus.write_byte(0xFF00, 0x42);
        bus.write_byte(0xFF0F, 0x00);

        let mut buttons = Buttons::default();

        buttons.set(Button::Start, true);

        assert!(!bus.set_buttons(buttons));

        // FF00 remains ordinary memory in flat test mode.
        assert_eq!(bus.read_byte(0xFF00), 0x42);
        assert_eq!(bus.read_byte(0xFF0F), 0x00);
        assert_eq!(bus.pending_interrupts(), 0);
    }

    #[test]
    fn transfers_wram_into_oam_using_dma() {
        let mut bus = create_test_bus();

        bus.write_byte(0xFF40, 0);

        for offset in 0..160u16 {
            bus.write_byte(0xC000 + offset, (offset + 1) as u8);
        }

        bus.write_byte(0xFF46, 0xC0);

        assert!(bus.oam_dma_active());

        // Starting DMA must not instantly copy all bytes.
        assert_eq!(bus.ppu().oam_bytes()[0], 0);

        bus.advance_cpu_cycles(4);

        assert_eq!(bus.ppu().oam_bytes()[0], 1);
        assert_eq!(bus.ppu().oam_bytes()[1], 0);

        bus.advance_cpu_cycles(636);

        assert!(!bus.oam_dma_active());

        for offset in 0..160u16 {
            assert_eq!(bus.read_byte(0xFE00 + offset), (offset + 1) as u8);
        }

        assert_eq!(bus.completed_oam_dma_transfers(), 1);
    }

    #[test]
    fn dma_bypasses_cpu_oam_access_restrictions() {
        let mut bus = create_test_bus();

        // The PPU starts in Mode 2.
        assert!(!bus.ppu().cpu_can_access_oam());

        bus.write_byte(0xC000, 0x42);
        bus.write_byte(0xFF46, 0xC0);

        bus.advance_cpu_cycles(4);

        // DMA accessed OAM despite the PPU being in Mode 2.
        assert_eq!(bus.ppu().oam_bytes()[0], 0x42);

        // The CPU still cannot access OAM.
        assert_eq!(bus.read_byte(0xFE00), 0xFF);
    }

    #[test]
    fn cpu_cannot_access_oam_during_dma() {
        let mut bus = create_test_bus();

        bus.write_byte(0xFF40, 0);
        bus.write_byte(0xFE00, 0x12);
        bus.write_byte(0xC000, 0x42);

        bus.write_byte(0xFF46, 0xC0);

        assert_eq!(bus.read_byte(0xFE00), 0xFF);

        bus.write_byte(0xFE00, 0x99);

        assert_eq!(bus.ppu().oam_bytes()[0], 0x12);

        bus.advance_cpu_cycles(640);

        assert_eq!(bus.read_byte(0xFE00), 0x42);

        bus.write_byte(0xFE00, 0x77);

        assert_eq!(bus.read_byte(0xFE00), 0x77);
    }

    #[test]
    fn dma_duration_follows_cpu_speed() {
        let mut bus = create_speed_switch_test_bus(Model::Cgb, 0xC0);

        bus.write_byte(0xFF40, 0);

        let initial_dots = bus.clock().total_dots();

        bus.write_byte(0xFF46, 0xC0);
        bus.advance_cpu_cycles(640);

        assert!(!bus.oam_dma_active());

        assert_eq!(bus.clock().total_dots() - initial_dots, 640);

        // Enter CGB double-speed mode.
        bus.write_byte(0xFF4D, 0x01);
        assert!(bus.complete_stop());

        let initial_dots = bus.clock().total_dots();

        bus.write_byte(0xFF46, 0xC0);
        bus.advance_cpu_cycles(640);

        assert!(!bus.oam_dma_active());

        assert_eq!(bus.clock().total_dots() - initial_dots, 320);

        assert_eq!(bus.completed_oam_dma_transfers(), 2);
    }

    #[test]
    fn dma_does_not_request_an_interrupt() {
        let mut bus = create_test_bus();

        bus.write_byte(0xFF40, 0);
        bus.write_byte(0xFF0F, 0);

        bus.write_byte(0xFF46, 0xC0);
        bus.advance_cpu_cycles(640);

        assert_eq!(bus.read_byte(0xFF0F), 0xE0);
    }

    #[test]
    fn flat_test_memory_bypasses_dma_hardware() {
        let mut bus = create_test_bus();

        bus.enable_flat_test_memory();

        bus.write_byte(0xFF46, 0xC0);
        bus.advance_cpu_cycles(640);

        assert_eq!(bus.read_byte(0xFF46), 0xC0);
        assert!(!bus.oam_dma_active());
        assert_eq!(bus.completed_oam_dma_transfers(), 0);
    }

    fn configure_vram_dma(bus: &mut Bus, source: u16, destination: u16, control: u8) {
        let [source_high, source_low] = source.to_be_bytes();

        let [destination_high, destination_low] = destination.to_be_bytes();

        bus.write_byte(0xFF51, source_high);
        bus.write_byte(0xFF52, source_low);
        bus.write_byte(0xFF53, destination_high);
        bus.write_byte(0xFF54, destination_low);
        bus.write_byte(0xFF55, control);
    }

    #[test]
    fn gdma_transfers_wram_into_vram() {
        let mut bus = create_speed_switch_test_bus(Model::Cgb, 0xC0);

        bus.write_byte(0xFF40, 0);

        for offset in 0..32u16 {
            bus.write_byte(0xC000 + offset, (offset + 1) as u8);
        }

        // Two blocks, 32 bytes.
        configure_vram_dma(&mut bus, 0xC000, 0x8000, 0x01);

        for offset in 0..32u16 {
            assert_eq!(bus.read_byte(0x8000 + offset), (offset + 1) as u8,);
        }

        assert_eq!(bus.read_byte(0xFF55), 0xFF);
        assert_eq!(bus.vram_dma_transferred_blocks(), 2);
    }

    #[test]
    fn gdma_respects_selected_vram_bank() {
        let mut bus = create_speed_switch_test_bus(Model::Cgb, 0xC0);

        bus.write_byte(0xFF40, 0);
        bus.write_byte(0xFF4F, 1);
        bus.write_byte(0xC000, 0xAB);

        configure_vram_dma(&mut bus, 0xC000, 0x8000, 0);

        assert_eq!(bus.ppu().vram_bank(0).unwrap()[0], 0,);

        assert_eq!(bus.ppu().vram_bank(1).unwrap()[0], 0xAB,);
    }

    #[test]
    fn vram_dma_masks_unused_address_bits() {
        let mut bus = create_speed_switch_test_bus(Model::Cgb, 0xC0);

        bus.write_byte(0xFF40, 0);
        bus.write_byte(0xC010, 0x42);

        configure_vram_dma(&mut bus, 0xC01F, 0xE02F, 0);

        assert_eq!(bus.read_byte(0x8020), 0x42);
        assert_eq!(bus.read_byte(0x802F), 0);
    }

    #[test]
    fn hdma_transfers_one_block_per_hblank() {
        let mut bus = create_speed_switch_test_bus(Model::Cgb, 0xC0);

        for offset in 0..32u16 {
            bus.write_byte(0xC000 + offset, (offset + 1) as u8);
        }

        configure_vram_dma(&mut bus, 0xC000, 0x8000, 0x81);

        assert!(bus.hblank_dma_active());

        assert_eq!(bus.read_byte(0xFF55), 0x01);

        bus.advance_cpu_cycles(248);

        assert_eq!(bus.ppu().vram_bank(0).unwrap()[0], 0,);

        bus.advance_cpu_cycles(4);

        assert_eq!(bus.ppu().vram_bank(0).unwrap()[0], 1,);

        assert_eq!(bus.ppu().vram_bank(0).unwrap()[16], 0,);

        assert_eq!(bus.read_byte(0xFF55), 0x00);

        bus.advance_cpu_cycles(456);

        assert_eq!(bus.ppu().vram_bank(0).unwrap()[16], 17,);

        assert!(!bus.hblank_dma_active());
        assert_eq!(bus.read_byte(0xFF55), 0xFF);
    }

    #[test]
    fn cancels_active_hblank_dma() {
        let mut bus = create_speed_switch_test_bus(Model::Cgb, 0xC0);

        configure_vram_dma(&mut bus, 0xC000, 0x8000, 0x81);

        bus.advance_cpu_cycles(252);

        assert_eq!(bus.vram_dma_transferred_blocks(), 1);

        // Cancel with one block outstanding.
        bus.write_byte(0xFF55, 0x00);

        assert!(!bus.hblank_dma_active());
        assert_eq!(bus.read_byte(0xFF55), 0x80);

        bus.advance_cpu_cycles(456);

        assert_eq!(bus.vram_dma_transferred_blocks(), 1);
    }

    #[test]
    fn gdma_stall_follows_hardware_dot_rate() {
        let mut bus = create_speed_switch_test_bus(Model::Cgb, 0xC0);

        bus.write_byte(0xFF40, 0);

        configure_vram_dma(&mut bus, 0xC000, 0x8000, 0);

        let initial_dots = bus.clock().total_dots();

        let stalled = bus.advance_cpu_cycles(4);

        assert_eq!(stalled, 32);

        assert_eq!(bus.clock().total_dots() - initial_dots, 36,);

        // Enter double-speed mode.
        bus.write_byte(0xFF4D, 0x01);
        assert!(bus.complete_stop());

        configure_vram_dma(&mut bus, 0xC000, 0x8000, 0);

        let initial_dots = bus.clock().total_dots();

        let stalled = bus.advance_cpu_cycles(4);

        assert_eq!(stalled, 64);

        assert_eq!(bus.clock().total_dots() - initial_dots, 34,);
    }

    #[test]
    fn vram_dma_is_unavailable_outside_native_cgb_mode() {
        let cases = [(Model::Dmg, 0x00), (Model::Dmg, 0x80), (Model::Cgb, 0x00)];

        for (model, cgb_flag) in cases {
            let mut bus = create_speed_switch_test_bus(model, cgb_flag);

            bus.write_byte(0xFF40, 0);
            bus.write_byte(0xC000, 0x42);

            configure_vram_dma(&mut bus, 0xC000, 0x8000, 0);

            for address in 0xFF51..=0xFF55 {
                assert_eq!(bus.read_byte(address), 0xFF);
            }

            assert_eq!(bus.read_byte(0x8000), 0);
            assert_eq!(bus.vram_dma_transferred_blocks(), 0);
        }
    }

    #[test]
    fn cpu_step_accounts_for_gdma_stall_cycles() {
        let mut bus = create_speed_switch_test_bus(Model::Cgb, 0xC0);

        let mut cpu = crate::cpu::Cpu::new();

        bus.write_byte(0xFF40, 0);

        bus.write_byte(0xFF51, 0xC1);
        bus.write_byte(0xFF52, 0);
        bus.write_byte(0xFF53, 0);
        bus.write_byte(0xFF54, 0);

        bus.write_byte(0xC100, 0x42);

        // LDH ($55), A
        bus.write_byte(0xC000, 0xE0);
        bus.write_byte(0xC001, 0x55);

        cpu.registers.pc = 0xC000;
        cpu.registers.a = 0;

        let step = cpu.step_event(&mut bus).unwrap();

        // 12 instruction cycles + 32 DMA stall cycles.
        assert_eq!(step.cycles, 44);
        assert_eq!(cpu.total_cycles(), 44);
        assert_eq!(bus.clock().total_cpu_t_cycles(), 44);

        assert_eq!(cpu.registers.pc, 0xC002);
        assert_eq!(bus.read_byte(0x8000), 0x42);
    }

    #[test]
    fn initializes_cgb_wram_bank_one() {
        let bus = create_speed_switch_test_bus(Model::Cgb, 0xC0);

        assert_eq!(bus.selected_wram_bank(), 1);
        assert_eq!(bus.read_byte(0xFF70), 0xF9);

        assert_eq!(bus.read_byte(0xC000), 0);
        assert_eq!(bus.read_byte(0xD000), 0);
    }
    #[test]
    fn preserves_all_seven_switchable_wram_banks() {
        let mut bus = create_speed_switch_test_bus(Model::Cgb, 0xC0);

        for bank in 1..=7u8 {
            bus.write_byte(0xFF70, bank);

            bus.write_byte(0xD000, bank);
            bus.write_byte(0xDFFF, bank + 0x10);
        }

        for bank in 1..=7u8 {
            bus.write_byte(0xFF70, bank);

            assert_eq!(bus.selected_wram_bank(), bank);

            assert_eq!(bus.read_byte(0xD000), bank);
            assert_eq!(bus.read_byte(0xDFFF), bank + 0x10);
        }
    }

    #[test]
    fn preserves_fixed_wram_bank_zero() {
        let mut bus = create_speed_switch_test_bus(Model::Cgb, 0xC0);

        bus.write_byte(0xC000, 0x42);
        bus.write_byte(0xCFFF, 0xAB);

        for bank in 0..=7u8 {
            bus.write_byte(0xFF70, bank);

            bus.write_byte(0xD000, 0x99);
            bus.write_byte(0xDFFF, 0x77);

            assert_eq!(bus.read_byte(0xC000), 0x42);
            assert_eq!(bus.read_byte(0xCFFF), 0xAB);
        }
    }
    #[test]
    fn svbk_zero_selects_bank_one_and_masks_unused_bits() {
        let mut bus = create_speed_switch_test_bus(Model::Cgb, 0xC0);

        bus.write_byte(0xFF70, 1);
        bus.write_byte(0xD000, 0x42);

        bus.write_byte(0xFF70, 0);

        assert_eq!(bus.selected_wram_bank(), 1);
        assert_eq!(bus.read_byte(0xFF70), 0xF8);
        assert_eq!(bus.read_byte(0xD000), 0x42);

        bus.write_byte(0xFF70, 0xFF);

        assert_eq!(bus.selected_wram_bank(), 7);
        assert_eq!(bus.read_byte(0xFF70), 0xFF);

        bus.write_byte(0xFF70, 0x80);

        assert_eq!(bus.selected_wram_bank(), 1);
        assert_eq!(bus.read_byte(0xFF70), 0xF8);
    }
    #[test]
    fn echo_ram_follows_selected_wram_bank() {
        let mut bus = create_speed_switch_test_bus(Model::Cgb, 0xC0);

        bus.write_byte(0xFF70, 2);

        bus.write_byte(0xD000, 0x12);
        bus.write_byte(0xFDFF, 0x34);

        assert_eq!(bus.read_byte(0xF000), 0x12);
        assert_eq!(bus.read_byte(0xDDFF), 0x34);

        bus.write_byte(0xFF70, 3);

        assert_eq!(bus.read_byte(0xF000), 0);
        assert_eq!(bus.read_byte(0xDDFF), 0);

        bus.write_byte(0xF000, 0xAB);

        assert_eq!(bus.read_byte(0xD000), 0xAB);

        bus.write_byte(0xFF70, 2);

        assert_eq!(bus.read_byte(0xD000), 0x12);
        assert_eq!(bus.read_byte(0xFDFF), 0x34);
    }

    #[test]
    fn wram_banking_is_unavailable_outside_native_cgb_mode() {
        let cases = [(Model::Dmg, 0x00), (Model::Dmg, 0x80), (Model::Cgb, 0x00)];

        for (model, cgb_flag) in cases {
            let mut bus = create_speed_switch_test_bus(model, cgb_flag);

            bus.write_byte(0xD000, 0x42);

            for bank in 0..=7u8 {
                bus.write_byte(0xFF70, bank);

                assert_eq!(bus.selected_wram_bank(), 1);
                assert_eq!(bus.read_byte(0xFF70), 0xFF);
                assert_eq!(bus.read_byte(0xD000), 0x42);
            }
        }
    }

    #[test]
    fn oam_dma_reads_selected_wram_bank() {
        let mut bus = create_speed_switch_test_bus(Model::Cgb, 0xC0);

        bus.write_byte(0xFF40, 0);

        bus.write_byte(0xFF70, 2);

        for offset in 0..160u16 {
            bus.write_byte(0xD000 + offset, 0x22);
        }

        bus.write_byte(0xFF70, 3);

        for offset in 0..160u16 {
            bus.write_byte(0xD000 + offset, 0x33);
        }

        // Transfer from physical WRAM bank three.
        bus.write_byte(0xFF46, 0xD0);
        bus.advance_cpu_cycles(640);

        assert!(bus.ppu().oam_bytes().iter().all(|&byte| byte == 0x33));

        // Transfer from physical WRAM bank two.
        bus.write_byte(0xFF70, 2);
        bus.write_byte(0xFF46, 0xD0);
        bus.advance_cpu_cycles(640);

        assert!(bus.ppu().oam_bytes().iter().all(|&byte| byte == 0x22));
    }

    #[test]
    fn vram_dma_reads_selected_wram_bank() {
        let mut bus = create_speed_switch_test_bus(Model::Cgb, 0xC0);

        bus.write_byte(0xFF40, 0);

        bus.write_byte(0xFF70, 2);
        bus.write_byte(0xD000, 0x22);

        bus.write_byte(0xFF70, 5);
        bus.write_byte(0xD000, 0x55);

        configure_vram_dma(&mut bus, 0xD000, 0x8000, 0);

        bus.advance_cpu_cycles(4);

        assert_eq!(bus.read_byte(0x8000), 0x55);

        bus.write_byte(0xFF70, 2);

        configure_vram_dma(&mut bus, 0xD000, 0x8010, 0);

        bus.advance_cpu_cycles(4);

        assert_eq!(bus.read_byte(0x8000), 0x55);
        assert_eq!(bus.read_byte(0x8010), 0x22);
    }

    #[test]
    fn flat_test_memory_bypasses_wram_banking() {
        let mut bus = create_speed_switch_test_bus(Model::Cgb, 0xC0);

        bus.enable_flat_test_memory();

        bus.write_byte(0xD000, 0x42);
        bus.write_byte(0xFF70, 0x07);

        assert_eq!(bus.read_byte(0xFF70), 0x07);
        assert_eq!(bus.read_byte(0xD000), 0x42);

        // The actual hardware register remains unchanged.
        assert_eq!(bus.selected_wram_bank(), 1);

        // Echo RAM is independent in flat memory mode.
        assert_eq!(bus.read_byte(0xF000), 0);
    }

    #[test]
    fn rtc_advances_independently_of_cpu_speed() {
        let mut rom = vec![0; 32 * 1024];

        rom[0x0143] = 0xC0;
        rom[0x0147] = 0x10;
        rom[0x0148] = 0x00;
        rom[0x0149] = 0x03;

        let mut checksum = 0u8;

        for &byte in &rom[0x0134..=0x014C] {
            checksum = checksum.wrapping_sub(byte).wrapping_sub(1);
        }

        rom[0x014D] = checksum;

        let cartridge = Cartridge::new(rom).unwrap();
        let mut bus = Bus::with_model(cartridge, Model::Cgb);

        // Disable LCD rendering for this timing test.
        bus.write_byte(0xFF40, 0);

        // Enable the RTC and select seconds.
        bus.write_byte(0x0000, 0x0A);
        bus.write_byte(0x4000, 0x08);

        // Advance one second at normal CPU speed.
        bus.advance_hardware(4_194_304);

        bus.write_byte(0x6000, 0);
        bus.write_byte(0x6000, 1);

        assert_eq!(bus.read_byte(0xA000), 1);

        // Switch to CGB double-speed mode.
        bus.write_byte(0xFF4D, 1);

        assert!(bus.complete_stop());
        assert_eq!(bus.cpu_speed(), CpuSpeed::Double);

        // Advance one second at double CPU speed.
        bus.advance_hardware(8_388_608);

        bus.write_byte(0x6000, 0);
        bus.write_byte(0x6000, 1);

        assert_eq!(bus.read_byte(0xA000), 2);
    }

    #[test]
    fn serial_requests_interrupt_on_transfer_completion() {
        let mut bus = create_test_bus();

        bus.write_byte(0xFF01, 0x41);
        bus.write_byte(0xFF02, 0x81);

        bus.advance_cpu_cycles(4092);

        assert_eq!(bus.read_byte(0xFF0F) & 0x08, 0);
        assert_ne!(bus.read_byte(0xFF02) & 0x80, 0);

        bus.advance_cpu_cycles(4);

        assert_eq!(bus.read_byte(0xFF01), 0xFF);
        assert_eq!(bus.read_byte(0xFF02) & 0x80, 0);
        assert_eq!(bus.read_byte(0xFF0F) & 0x08, 0x08);

        // The interrupt is requested even when IE is disabled.
        assert_eq!(bus.pending_interrupts(), 0);

        bus.write_byte(0xFFFF, 0x08);

        assert_eq!(bus.pending_interrupts(), 0x08);

        bus.acknowledge_interrupt(0x08);

        bus.advance_cpu_cycles(4096);

        assert_eq!(bus.read_byte(0xFF0F) & 0x08, 0);
    }

    #[test]
    fn cgb_supports_fast_serial_transfers() {
        let mut bus = create_speed_switch_test_bus(Model::Cgb, 0xC0);

        bus.write_byte(0xFF01, 0x42);
        bus.write_byte(0xFF02, 0x83);

        bus.advance_cpu_cycles(124);

        assert_eq!(bus.read_byte(0xFF0F) & 0x08, 0);

        bus.advance_cpu_cycles(4);

        assert_eq!(bus.read_byte(0xFF0F) & 0x08, 0x08);
        assert_eq!(bus.read_byte(0xFF01), 0xFF);
    }

    #[test]
    fn serial_clock_scales_with_cpu_speed() {
        let mut bus = create_speed_switch_test_bus(Model::Cgb, 0xC0);

        bus.write_byte(0xFF4D, 0x01);

        assert!(bus.complete_stop());
        assert_eq!(bus.cpu_speed(), CpuSpeed::Double);

        let initial_dots = bus.clock().total_dots();

        bus.write_byte(0xFF01, 0x42);
        bus.write_byte(0xFF02, 0x81);

        bus.advance_cpu_cycles(4096);

        assert_eq!(bus.read_byte(0xFF0F) & 0x08, 0x08);
        assert_eq!(bus.read_byte(0xFF01), 0xFF);

        // The same number of CPU cycles now represents
        // half as many hardware dots.
        assert_eq!(bus.clock().total_dots() - initial_dots, 2048);
    }

    #[test]
    fn serial_capture_is_optional_and_can_be_drained() {
        let mut bus = create_test_bus();

        // Capture is disabled by default.
        bus.write_byte(0xFF01, b'A');
        bus.write_byte(0xFF02, 0x81);

        bus.advance_cpu_cycles(4096);

        assert_eq!(bus.take_serial_output(), (Vec::new(), 0));

        bus.set_serial_capture(true);

        bus.write_byte(0xFF01, b'B');
        bus.write_byte(0xFF02, 0x81);

        bus.advance_cpu_cycles(4092);

        // Incomplete transfers must not be captured.
        assert_eq!(bus.take_serial_output(), (Vec::new(), 0));

        bus.advance_cpu_cycles(4);

        assert_eq!(bus.take_serial_output(), (vec![b'B'], 0));

        // Reading the output drains the capture buffer.
        assert_eq!(bus.take_serial_output(), (Vec::new(), 0));
    }

    #[test]
    fn serial_capture_prevents_unbounded_growth() {
        let mut bus = create_test_bus();

        bus.set_serial_capture(true);

        // Exercise the completed-transfer handler directly.
        for _ in 0..SERIAL_CAPTURE_LIMIT + 1 {
            bus.complete_serial_transfer(b'A');
        }

        let (output, dropped) = bus.take_serial_output();

        assert_eq!(output.len(), SERIAL_CAPTURE_LIMIT);
        assert_eq!(dropped, 1);

        assert_eq!(bus.take_serial_output(), (Vec::new(), 0));
    }

    #[test]
    fn external_serial_clock_exchanges_bytes() {
        let mut bus = create_test_bus();

        bus.set_serial_capture(true);

        bus.write_byte(0xFF01, 0xA5);

        // Start transfer using external clock.
        bus.write_byte(0xFF02, 0x80);

        let incoming = 0x3C;
        let mut outgoing = 0u8;

        for bit in (0..8).rev() {
            let incoming_bit = incoming & (1 << bit) != 0;

            let outgoing_bit = bus.clock_serial_external_bit(incoming_bit).unwrap();

            outgoing = (outgoing << 1) | u8::from(outgoing_bit);

            if bit != 0 {
                assert_eq!(bus.read_byte(0xFF0F) & 0x08, 0);
            }
        }

        assert_eq!(outgoing, 0xA5);
        assert_eq!(bus.read_byte(0xFF01), 0x3C);

        assert_eq!(bus.read_byte(0xFF02) & 0x80, 0);
        assert_eq!(bus.read_byte(0xFF0F) & 0x08, 0x08);

        assert_eq!(bus.take_serial_output(), (vec![0xA5], 0));

        // Additional pulses must not transfer more data.
        assert_eq!(bus.clock_serial_external_bit(true), None);
    }

    #[test]
    fn routes_apu_registers() {
        let mut bus = create_test_bus();

        assert_eq!(bus.read_byte(0xFF26), 0xF1);

        // Disable and re-enable the APU.
        bus.write_byte(0xFF26, 0);
        assert_eq!(bus.read_byte(0xFF26), 0x70);

        bus.write_byte(0xFF26, 0x80);
        assert_eq!(bus.read_byte(0xFF26), 0xF0);

        // Configure master volume and stereo routing.
        bus.write_byte(0xFF24, 0x77);
        bus.write_byte(0xFF25, 0xFF);

        assert_eq!(bus.read_byte(0xFF24), 0x77);
        assert_eq!(bus.read_byte(0xFF25), 0xFF);

        // Enable and trigger channel 1.
        bus.write_byte(0xFF12, 0xF0);
        bus.write_byte(0xFF14, 0x80);

        assert_eq!(bus.read_byte(0xFF26), 0xF1);
    }

    #[test]
    fn routes_apu_wave_ram() {
        let mut bus = create_test_bus();

        for offset in 0..16u16 {
            bus.write_byte(0xFF30 + offset, offset as u8);
        }

        bus.write_byte(0xFF26, 0);

        for offset in 0..16u16 {
            assert_eq!(bus.read_byte(0xFF30 + offset), offset as u8);
        }
    }

    #[test]
    fn apu_length_follows_normal_speed_divider() {
        let mut bus = create_test_bus();

        bus.write_byte(0xFF26, 0);
        bus.write_byte(0xFF26, 0x80);

        // Two length counter ticks.
        bus.write_byte(0xFF11, 62);
        bus.write_byte(0xFF12, 0xF0);
        bus.write_byte(0xFF14, 0xC0);

        bus.advance_hardware(8191);

        assert_eq!(bus.read_byte(0xFF26), 0xF1);

        // Step 0.
        bus.advance_hardware(1);

        assert_eq!(bus.read_byte(0xFF26), 0xF1);

        // Advance to immediately before step 2.
        bus.advance_hardware(16_383);

        assert_eq!(bus.read_byte(0xFF26), 0xF1);

        bus.advance_hardware(1);

        assert_eq!(bus.read_byte(0xFF26), 0xF0);
    }

    #[test]
    fn apu_length_follows_double_speed_divider() {
        let mut bus = create_speed_switch_test_bus(Model::Cgb, 0xC0);

        bus.write_byte(0xFF4D, 0x01);

        assert!(bus.complete_stop());
        assert_eq!(bus.cpu_speed(), CpuSpeed::Double);

        bus.write_byte(0xFF26, 0);
        bus.write_byte(0xFF26, 0x80);

        bus.write_byte(0xFF11, 63);
        bus.write_byte(0xFF12, 0xF0);
        bus.write_byte(0xFF14, 0xC0);

        bus.advance_hardware(16_383);

        assert_eq!(bus.read_byte(0xFF26), 0xF1);

        bus.advance_hardware(1);

        assert_eq!(bus.read_byte(0xFF26), 0xF0);

        // The elapsed real hardware time is unchanged.
        assert_eq!(bus.clock().total_dots(), 8192);
    }

    #[test]
    fn div_reset_can_clock_apu_length() {
        let mut bus = create_test_bus();

        bus.write_byte(0xFF26, 0);
        bus.write_byte(0xFF26, 0x80);

        bus.write_byte(0xFF11, 63);
        bus.write_byte(0xFF12, 0xF0);
        bus.write_byte(0xFF14, 0xC0);

        // Divider bit 12 is still low.
        bus.advance_hardware(4095);

        bus.write_byte(0xFF04, 0);

        assert_eq!(bus.read_byte(0xFF26), 0xF1);

        // Divider bit 12 is now high.
        bus.advance_hardware(4096);

        assert_eq!(bus.read_byte(0xFF26), 0xF1);

        // Other timer register writes must not clock APU.
        bus.write_byte(0xFF05, 0);
        bus.write_byte(0xFF06, 0);
        bus.write_byte(0xFF07, 0);

        assert_eq!(bus.read_byte(0xFF26), 0xF1);

        // Resetting DIV produces a falling edge.
        bus.write_byte(0xFF04, 0);

        assert_eq!(bus.read_byte(0xFF26), 0xF0);
    }

    #[test]
    fn apu_handles_multiple_divider_edges() {
        let mut bus = create_test_bus();

        bus.write_byte(0xFF26, 0);
        bus.write_byte(0xFF26, 0x80);

        // Five length counter ticks.
        bus.write_byte(0xFF11, 59);
        bus.write_byte(0xFF12, 0xF0);
        bus.write_byte(0xFF14, 0xC0);

        // Eight frame sequencer steps, including four
        // length clocks and full divider wraparound.
        bus.advance_hardware(65_536);

        assert_eq!(bus.read_byte(0xFF26), 0xF1);

        // Step 0 of the next frame sequencer cycle.
        bus.advance_hardware(8192);

        assert_eq!(bus.read_byte(0xFF26), 0xF0);
    }

    #[test]
    fn speed_switch_can_clock_apu_length() {
        let mut bus = create_speed_switch_test_bus(Model::Cgb, 0xC0);

        bus.write_byte(0xFF26, 0);
        bus.write_byte(0xFF26, 0x80);

        bus.write_byte(0xFF11, 63);
        bus.write_byte(0xFF12, 0xF0);
        bus.write_byte(0xFF14, 0xC0);

        // Normal-speed APU divider signal becomes high.
        bus.advance_hardware(4096);

        assert_eq!(bus.read_byte(0xFF26), 0xF1);

        bus.write_byte(0xFF4D, 0x01);

        assert!(bus.complete_stop());

        // Resetting the divider clocks the final length
        // tick before the CPU speed changes.
        assert_eq!(bus.read_byte(0xFF26), 0xF0);
        assert_eq!(bus.cpu_speed(), CpuSpeed::Double);
    }

    #[test]
    fn cgb_exposes_read_only_pcm12() {
        let mut bus = create_speed_switch_test_bus(Model::Cgb, 0xC0);

        bus.write_byte(0xFF26, 0);
        bus.write_byte(0xFF26, 0x80);

        bus.write_byte(0xFF16, 0x80);
        bus.write_byte(0xFF17, 0xA0);
        bus.write_byte(0xFF18, 0xFF);
        bus.write_byte(0xFF19, 0x87);

        assert_eq!(bus.read_byte(0xFF76), 0);

        bus.advance_hardware(20);

        assert_eq!(bus.read_byte(0xFF76), 0xA0);

        bus.write_byte(0xFF76, 0xFF);

        assert_eq!(bus.read_byte(0xFF76), 0xA0);
    }

    #[test]
    fn dmg_cannot_access_pcm12() {
        let bus = create_speed_switch_test_bus(Model::Dmg, 0x00);

        assert_eq!(bus.read_byte(0xFF76), 0xFF);
    }

    #[test]
    fn pulse_pitch_is_independent_of_cpu_speed() {
        let mut normal = create_speed_switch_test_bus(Model::Cgb, 0xC0);

        let mut double = create_speed_switch_test_bus(Model::Cgb, 0xC0);

        double.write_byte(0xFF4D, 1);

        assert!(double.complete_stop());

        for bus in [&mut normal, &mut double] {
            bus.write_byte(0xFF26, 0);
            bus.write_byte(0xFF26, 0x80);

            bus.write_byte(0xFF16, 0x80);
            bus.write_byte(0xFF17, 0xA0);
            bus.write_byte(0xFF18, 0xFF);
            bus.write_byte(0xFF19, 0x87);
        }

        normal.advance_hardware(19);
        double.advance_hardware(38);

        assert_eq!(normal.read_byte(0xFF76), 0);
        assert_eq!(double.read_byte(0xFF76), 0);

        normal.advance_hardware(1);
        double.advance_hardware(2);

        assert_eq!(normal.read_byte(0xFF76), 0xA0);
        assert_eq!(double.read_byte(0xFF76), 0xA0);

        assert_eq!(normal.clock().total_dots(), double.clock().total_dots());
    }

    #[test]
    fn cgb_exposes_read_only_pcm34() {
        let mut bus = create_speed_switch_test_bus(Model::Cgb, 0xC0);

        bus.write_byte(0xFF30, 0xAB);

        bus.write_byte(0xFF1A, 0x80);
        bus.write_byte(0xFF1C, 0x20);
        bus.write_byte(0xFF1D, 0xFF);
        bus.write_byte(0xFF1E, 0x87);

        bus.advance_hardware(2);

        assert_eq!(bus.read_byte(0xFF77), 0x0B);

        // PCM34 is read-only.
        bus.write_byte(0xFF77, 0xFF);

        assert_eq!(bus.read_byte(0xFF77), 0x0B);

        let dmg = create_speed_switch_test_bus(Model::Dmg, 0x00);

        assert_eq!(dmg.read_byte(0xFF77), 0xFF);
    }

    #[test]
    fn wave_pitch_is_independent_of_cpu_speed() {
        let mut normal = create_speed_switch_test_bus(Model::Cgb, 0xC0);

        let mut double = create_speed_switch_test_bus(Model::Cgb, 0xC0);

        double.write_byte(0xFF4D, 1);

        assert!(double.complete_stop());

        for bus in [&mut normal, &mut double] {
            bus.write_byte(0xFF30, 0xAB);

            bus.write_byte(0xFF1A, 0x80);
            bus.write_byte(0xFF1C, 0x20);
            bus.write_byte(0xFF1D, 0xFF);
            bus.write_byte(0xFF1E, 0x87);
        }

        normal.advance_hardware(1);
        double.advance_hardware(2);

        assert_eq!(normal.read_byte(0xFF77), 0);
        assert_eq!(double.read_byte(0xFF77), 0);

        normal.advance_hardware(1);
        double.advance_hardware(2);

        assert_eq!(normal.read_byte(0xFF77), 0x0B);
        assert_eq!(double.read_byte(0xFF77), 0x0B);

        assert_eq!(normal.clock().total_dots(), double.clock().total_dots());
    }

    #[test]
    fn cgb_exposes_noise_pcm_output() {
        let mut bus = create_speed_switch_test_bus(Model::Cgb, 0xC0);

        bus.write_byte(0xFF21, 0xF0);
        bus.write_byte(0xFF22, 0x08);
        bus.write_byte(0xFF23, 0x80);

        assert_eq!(bus.read_byte(0xFF77), 0x00);

        bus.advance_hardware(56);

        assert_eq!(bus.read_byte(0xFF77), 0xF0);

        // PCM34 is read-only.
        bus.write_byte(0xFF77, 0x42);

        assert_eq!(bus.read_byte(0xFF77), 0xF0);
    }

    #[test]
    fn noise_frequency_is_independent_of_cpu_speed() {
        let mut normal = create_speed_switch_test_bus(Model::Cgb, 0xC0);

        let mut double = create_speed_switch_test_bus(Model::Cgb, 0xC0);

        // Switch the second bus to double speed.
        double.write_byte(0xFF4D, 0x01);

        assert!(double.complete_stop());

        assert_eq!(double.cpu_speed(), CpuSpeed::Double);

        for bus in [&mut normal, &mut double] {
            bus.write_byte(0xFF21, 0xF0);
            bus.write_byte(0xFF22, 0x08);
            bus.write_byte(0xFF23, 0x80);
        }

        normal.advance_hardware(55);
        double.advance_hardware(110);

        assert_eq!(normal.read_byte(0xFF77), 0x00);
        assert_eq!(double.read_byte(0xFF77), 0x00);

        normal.advance_hardware(1);
        double.advance_hardware(2);

        assert_eq!(normal.read_byte(0xFF77), 0xF0);
        assert_eq!(double.read_byte(0xFF77), 0xF0);

        assert_eq!(normal.clock().total_dots(), double.clock().total_dots(),);
    }
    #[test]
    fn exposes_queued_audio_samples_through_bus() {
        let mut bus = create_speed_switch_test_bus(Model::Cgb, 0xC0);

        bus.set_audio_enabled(true);

        // Power off the APU for predictable silent output.
        bus.write_byte(0xFF26, 0x00);

        bus.advance_hardware(88);

        assert_eq!(bus.audio_samples_available(), 1);

        let mut samples = vec![[1, 2]];

        assert_eq!(bus.drain_audio_samples(&mut samples), 1,);

        assert_eq!(samples, vec![[1, 2], [0, 0]]);

        assert_eq!(bus.audio_samples_available(), 0);
    }

    #[test]
    fn audio_sample_rate_is_independent_of_cpu_speed() {
        let mut normal = create_speed_switch_test_bus(Model::Cgb, 0xC0);

        let mut double = create_speed_switch_test_bus(Model::Cgb, 0xC0);

        // Reset the APU configuration on both buses.
        normal.write_byte(0xFF26, 0x00);
        double.write_byte(0xFF26, 0x00);

        // Enable double-speed mode.
        double.write_byte(0xFF4D, 0x01);

        assert!(double.complete_stop());

        assert_eq!(double.cpu_speed(), CpuSpeed::Double);

        // Configure both APUs identically.
        for bus in [&mut normal, &mut double] {
            bus.write_byte(0xFF26, 0x80);

            bus.write_byte(0xFF24, 0x77);
            bus.write_byte(0xFF25, 0x88);

            bus.write_byte(0xFF21, 0xF0);
            bus.write_byte(0xFF22, 0x08);
            bus.write_byte(0xFF23, 0x80);

            bus.set_audio_enabled(true);
        }

        normal.advance_hardware(84);
        double.advance_hardware(168);

        assert_eq!(normal.audio_samples_available(), 0);
        assert_eq!(double.audio_samples_available(), 0);

        normal.advance_hardware(4);
        double.advance_hardware(8);

        assert_eq!(normal.audio_samples_available(), 1);
        assert_eq!(double.audio_samples_available(), 1);

        let mut normal_samples = Vec::new();

        let mut double_samples = Vec::new();

        normal.drain_audio_samples(&mut normal_samples);

        double.drain_audio_samples(&mut double_samples);

        assert_eq!(normal_samples, double_samples);

        assert_eq!(normal.clock().total_dots(), double.clock().total_dots(),);
    }

    #[test]
    fn host_fast_forward_preserves_hardware_clock_behavior() {
        let mut bus = create_speed_switch_test_bus(Model::Cgb, 0xC0);

        bus.set_run_speed(RunSpeed::X4);

        bus.advance_hardware(88);

        assert_eq!(bus.clock().total_dots(), 88,);

        assert_eq!(bus.clock().total_cpu_t_cycles(), 88,);

        assert_eq!(bus.cpu_speed(), CpuSpeed::Normal,);
    }
}
