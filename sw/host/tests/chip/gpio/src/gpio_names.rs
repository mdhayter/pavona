// Copyright Mark Hayter.
// Licensed under the Apache License, Version 2.0, see LICENSE for details.
// SPDX-License-Identifier: Apache-2.0

//! Pinmux names of the GPIOs, shared by the GPIO tests.

/// Returns the index of GPIO `name` (`GpioGpio<index>`), the pinmux name of both its peripheral
/// input and its output selector.
pub fn gpio_index(name: &str) -> u32 {
    name.strip_prefix("GpioGpio")
        .and_then(|index| index.parse().ok())
        .unwrap_or_else(|| panic!("{name} is not a GPIO"))
}
