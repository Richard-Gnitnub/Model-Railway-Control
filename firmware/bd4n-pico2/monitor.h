/* SPDX-License-Identifier: GPL-3.0-only */
#ifndef BD4N_MONITOR_H
#define BD4N_MONITOR_H

#include <stdbool.h>
#include <stdint.h>

enum { BD4N_CHANNELS = 4 };

typedef enum {
    BD4N_POSITIVE,
    BD4N_NEGATIVE,
} Bd4nPolarity;

typedef enum {
    BD4N_UNKNOWN,
    BD4N_CLEAR,
    BD4N_OCCUPIED,
} Bd4nBlockState;

typedef struct {
    uint64_t sampled_at;
    uint64_t clear_since;
    uint64_t fault_at;
    Bd4nBlockState state;
    bool sampled;
    bool clear_candidate;
    bool faulted;
} Bd4nChannel;

typedef struct {
    uint64_t last_edge_at;
    uint64_t last_packet_at;
    uint16_t first_half_width;
    Bd4nPolarity polarity;
    unsigned confirmed_packets;
    unsigned preamble_halves;
    unsigned byte_count;
    unsigned bit_count;
    uint8_t byte;
    uint8_t checksum;
    bool edge_seen;
    bool in_packet;
} Bd4nDcc;

typedef struct {
    Bd4nDcc dcc;
    Bd4nChannel channels[BD4N_CHANNELS];
    uint64_t supply_at;
    uint64_t fault_at;
    uint64_t heartbeat_started_at;
    int32_t supply_mv;
    bool supply_seen;
    bool faulted;
    bool heartbeat_running;
} Bd4nMonitor;

typedef struct {
    uint8_t clear;
    uint8_t occupied;
    bool valid;
    bool heartbeat;
} Bd4nOutputs;

/* Call from one owner with monotonic microseconds. The adapter queues IRQ
 * timestamps and supplies only newly completed ADC conversions. */
void bd4n_monitor_init(Bd4nMonitor *monitor);
void bd4n_monitor_polarity(Bd4nMonitor *monitor, uint64_t now_us, Bd4nPolarity polarity);
void bd4n_monitor_dcc_fault(Bd4nMonitor *monitor, uint64_t now_us);
void bd4n_monitor_adc_fault(Bd4nMonitor *monitor, uint64_t now_us);
void bd4n_monitor_supply(Bd4nMonitor *monitor, uint64_t now_us, int32_t supply_mv);
void bd4n_monitor_channel(Bd4nMonitor *monitor, uint64_t now_us, unsigned channel, int32_t level_mv);
Bd4nOutputs bd4n_monitor_outputs(Bd4nMonitor *monitor, uint64_t now_us);

#endif
