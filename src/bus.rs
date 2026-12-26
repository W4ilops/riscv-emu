use std::io::{self, Write};

use crate::error::CpuError;
use crate::memory::Memory;

const RAM_BASE: u64 = 0x8000_0000;
const UART_BASE: u64 = 0x1000_0000;
const UART_SIZE: u64 = 0x100;

// 16550-compatible register offsets (byte-wide, 0..=7).
const UART_THR: u64 = 0; // transmit holding (write); divisor LSB when DLAB=1
const UART_IER: u64 = 1; // interrupt enable; divisor MSB when DLAB=1
const UART_LCR: u64 = 3; // line control
const UART_LSR: u64 = 5; // line status
const UART_LAST_REG: u64 = 7;
const UART_LCR_DLAB: u8 = 0x80;
const UART_LSR_THRE: u64 = 0x20; // transmit holding register empty
const UART_LSR_TEMT: u64 = 0x40; // transmitter empty

pub struct Bus {
	memory: Memory,
	ram_size: usize,
	uart_lcr: u8,
}

impl Bus {
	pub fn new(ram_size: usize) -> Self {
		Self {
			memory: Memory::new(RAM_BASE, ram_size),
			ram_size,
			uart_lcr: 0,
		}
	}

	pub fn load(&self, addr: u64, width: u8) -> Result<u64, CpuError> {
		if in_range(addr, RAM_BASE, self.ram_size as u64) {
			return self.memory.load(addr, width);
		}

		if in_range(addr, UART_BASE, UART_SIZE) {
			return self.load_uart(addr, width);
		}

		Err(CpuError::BusError(addr))
	}

	fn load_uart(&self, addr: u64, width: u8) -> Result<u64, CpuError> {
		let offset = addr - UART_BASE;
		if width != 1 || offset > UART_LAST_REG {
			return Err(CpuError::BusError(addr));
		}

		// No receive path: the transmitter is always ready and no input
		// is ever pending. Other registers read as zero.
		Ok(match offset {
			UART_LSR => UART_LSR_THRE | UART_LSR_TEMT,
			UART_LCR => self.uart_lcr as u64,
			_ => 0,
		})
	}

	pub fn store(&mut self, addr: u64, width: u8, value: u64) -> Result<(), CpuError> {
		if in_range(addr, RAM_BASE, self.ram_size as u64) {
			return self.memory.store(addr, width, value);
		}

		if in_range(addr, UART_BASE, UART_SIZE) {
			return self.store_uart(addr, width, value);
		}

		Err(CpuError::BusError(addr))
	}

	fn store_uart(&mut self, addr: u64, width: u8, value: u64) -> Result<(), CpuError> {
		let offset = addr - UART_BASE;
		if width != 1 || offset > UART_LAST_REG {
			return Err(CpuError::BusError(addr));
		}

		let byte = (value & 0xff) as u8;
		let dlab = self.uart_lcr & UART_LCR_DLAB != 0;
		match offset {
			UART_LCR => {
				self.uart_lcr = byte;
				return Ok(());
			}
			// Divisor latch (baud rate) writes have no effect here.
			UART_THR | UART_IER if dlab => return Ok(()),
			UART_THR => {}
			// IER/FCR/MCR/SCR writes during driver init are accepted and ignored.
			_ => return Ok(()),
		}

		let mut stdout = io::stdout();
		stdout.write_all(&[byte]).map_err(|_| CpuError::BusError(addr))?;
		stdout.flush().map_err(|_| CpuError::BusError(addr))?;

		Ok(())
	}

	pub fn load_bytes(&mut self, addr: u64, bytes: &[u8]) -> Result<(), CpuError> {
		for (offset, byte) in bytes.iter().copied().enumerate() {
			self.store(addr + offset as u64, 1, byte as u64)?;
		}

		Ok(())
	}
}

fn in_range(addr: u64, base: u64, size: u64) -> bool {
	addr >= base && addr < base + size
}

#[cfg(test)]
mod tests {
	use super::{Bus, UART_BASE};

	#[test]
	fn uart_lsr_reports_transmitter_ready() {
		let bus = Bus::new(0x100);
		assert_eq!(bus.load(UART_BASE + 5, 1).unwrap() & 0x60, 0x60);
		assert_eq!(bus.load(UART_BASE + 1, 1).unwrap(), 0);
		assert!(bus.load(UART_BASE + 8, 1).is_err());
		assert!(bus.load(UART_BASE + 5, 4).is_err());
	}

	#[test]
	fn uart_init_sequence_is_accepted() {
		// The 16550 init sequence xv6 uses: disable interrupts, set the
		// baud divisor through the DLAB latch, 8N1, reset FIFOs, enable.
		let mut bus = Bus::new(0x100);
		for (offset, value) in [(1, 0x00), (3, 0x80), (0, 0x03), (1, 0x00), (3, 0x03), (2, 0x07), (1, 0x03)] {
			bus.store(UART_BASE + offset, 1, value).unwrap();
		}
		assert_eq!(bus.load(UART_BASE + 3, 1).unwrap(), 0x03);
		assert!(bus.store(UART_BASE + 8, 1, 0).is_err());
	}
}
