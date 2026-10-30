# OpenTitanTool

The OpenTitanTool is a CLI tool for interacting with a device via the various platforms available for development.

Operations supported by OpenTitanTool include:

* Flashing a bitstream to an FPGA board.
* Bootstrapping (flashing) software onto a device.
* Connecting to a device's console.
* Manipulating a device's GPIO pins, particularly for "[strapping][]".

## Building

OpenTitanTool is written in Rust and built using Bazel.
It is used throughout the repository for executing tests.

To build and run the tool manually:

```sh
./bazelisk.sh build //sw/host/opentitantool
./bazelisk.sh run //sw/host/opentitantool -- help
```

## Configuration

OpenTitanTool reads additional CLI arguments from the file at `$HOME/.config/opentitantool/config`.

## Selecting the top

OpenTitanTool is the same for every top: addresses, pinmux tables and the other per-top details
come from a description of the chip's top, which commands that need them load at run time. Select
it with `--top`, giving either the name of a built-in top (`egret`, `dragonfly`,
`scafi_deprecated`; `--help` lists them) or the path of a `top_<top>.host.json` description, such
as one generated for a top kept in another repository:

```sh
./bazelisk.sh run //sw/host/opentitantool -- --top=egret --interface=hyper340 ...
```

`$TARGET_CHIP_TOP` gives the top when `--top` is not on the command line, and overrides a `--top`
in the configuration file. There is no default: a command that needs the top fails with "No top
selected" without one. Tests run by Bazel get `--top` from their exec env.

[strapping]: ../../../hw/top_egret/ip_autogen/pinmux/doc/theory_of_operation.md#strap-sampling-and-tap-isolation
