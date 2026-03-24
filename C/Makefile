CC      = gcc
CFLAGS  = -std=c11 -O3 -Wall -Wextra -pthread
TARGET  = bench

.PHONY: all bench clean

all: $(TARGET)

$(TARGET): bench_main.c include/lockfree_queue.h
	$(CC) $(CFLAGS) -o $(TARGET) bench_main.c

bench: $(TARGET)
	./$(TARGET)

clean:
	rm -f $(TARGET)
