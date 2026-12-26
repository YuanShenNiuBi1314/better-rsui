# ESP32 port (stub, not flashed by CI)

`brsui_micro` itself is MCU-agnostic C99: it only needs `stdint.h` and `string.h`,
never allocates, and never touches an SDK. `brs_esp32_port.h` shows the glue for an
ILI9341 / ST7789 style SPI panel:

* one framebuffer-free band buffer (`width * 16` RGB565 = 7.5 KiB for 240 px),
* `flush` pushes a band with `esp_lcd_panel_draw_bitmap` (or your own SPI burst),
* `glyph` can call your external CJK font ROM (e.g. W25Q flash) and draw with
  `brs`-style pixels; return the advance, or 0 to fall back to a '?' box,
* feed pages from UART / BLE / Wi-Fi with `brs_page_begin/feed/end`; because the
  parser works on a staging slot, a dropped connection mid-page leaves the old
  screen running.

Testing is done on the host (`make test`, `make sim`); this folder is a reference
port only and is intentionally not built by the repository CI.
