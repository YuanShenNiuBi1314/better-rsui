# better-rsui 0.3.0-micro -- host build, sanitizer tests, simulator, sizes
CC      ?= cc
CFLAGS  ?= -std=c99 -Os -Wall -Wextra -Werror -pedantic -ffunction-sections -fdata-sections
BUILD   ?= build

.PHONY: all test sim size clean
all: $(BUILD)/libbrsui_micro.a

$(BUILD):
	mkdir -p $(BUILD)

$(BUILD)/brsui_micro.o: brsui_micro.c brsui_micro.h | $(BUILD)
	$(CC) $(CFLAGS) -c $< -o $@

$(BUILD)/libbrsui_micro.a: $(BUILD)/brsui_micro.o
	$(AR) rcs $@ $<

test: | $(BUILD)
	$(CC) -std=c99 -O1 -g -Wall -Wextra -Werror -fsanitize=address,undefined \
	    brsui_micro.c tests/test_micro.c -o $(BUILD)/test_micro
	./$(BUILD)/test_micro

sim: | $(BUILD)
	$(CC) -std=c99 -O2 -Wall -Wextra -Werror brsui_micro.c sim/sim.c -o $(BUILD)/brsui_sim

size: | $(BUILD)
	$(CC) -std=c99 -Os -ffunction-sections -fdata-sections -Wall -Wextra -c brsui_micro.c -o $(BUILD)/size_host.o
	@size $(BUILD)/size_host.o
	@echo "(cross sizes below are only built when the toolchain exists)"
	@for cc in $$HOME/.espressif/tools/xtensa-esp-elf/*/xtensa-esp-elf/bin/xtensa-esp-elf-gcc \
	           $$HOME/.espressif/tools/riscv32-esp-elf/*/riscv32-esp-elf/bin/riscv32-esp-elf-gcc; do \
	    if [ -x "$$cc" ]; then \
	        name=$$(basename $$(dirname $$(dirname "$$cc"))); \
	        echo "--- $$name"; \
	        "$$cc" -std=c99 -Os -ffunction-sections -fdata-sections -Wall -Wextra -c brsui_micro.c -o $(BUILD)/size_$$name.o && \
	        "$${cc%gcc}size" $(BUILD)/size_$$name.o; \
	    fi; \
	done
clean:
	rm -rf $(BUILD)
