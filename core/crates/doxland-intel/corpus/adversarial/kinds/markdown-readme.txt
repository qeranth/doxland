# plant-timer

A tiny command-line reminder for watering house plants.

## Install

1. Download the release for your system.
2. Put the binary somewhere on your `PATH`.
3. Run it once to create the config file.

## Usage

```
plant-timer add fern --every 4d
plant-timer list
```

The config lives in `~/.config/plant-timer.toml`. See **Settings** below for the options.

## Settings

- `quiet_hours`: no reminders at night
- `units`: days or weeks
