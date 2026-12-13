/* SPDX-License-Identifier: GPL-3.0-only */
#include "monitor.h"

#include <assert.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>

enum {
    SCAN_INTERVAL_US = 5000,
    HALF_ONE_US = 58,
    HALF_ZERO_US = 100,
    ADC_MAX_AGE_US = 25000,
    HEARTBEAT_HALF_PERIOD_US = 125000,
    ALL_CHANNELS = (1 << BD4N_CHANNELS) - 1,
};

typedef struct {
    Bd4nMonitor monitor;
    uint64_t now;
    uint64_t next_scan;
    int32_t supply_mv;
    int32_t level_mv[BD4N_CHANNELS];
    unsigned scan_mask;
    bool scan_supply;
    uint64_t heartbeat_edges[16];
    unsigned heartbeat_edge_count;
    bool last_valid;
    bool last_heartbeat;
} Bench;

static Bd4nOutputs read_outputs(Bench *bench)
{
    Bd4nOutputs outputs = bd4n_monitor_outputs(&bench->monitor, bench->now);
    assert((outputs.clear & outputs.occupied) == 0);
    assert(((outputs.clear | outputs.occupied) & ~ALL_CHANNELS) == 0);
    if (!outputs.valid) {
        assert(outputs.clear == 0);
        assert(outputs.occupied == 0);
        assert(!outputs.heartbeat);
    }
    if (outputs.valid && bench->last_valid &&
        outputs.heartbeat != bench->last_heartbeat &&
        bench->heartbeat_edge_count < 16) {
        bench->heartbeat_edges[bench->heartbeat_edge_count++] = bench->now;
    }
    bench->last_valid = outputs.valid;
    bench->last_heartbeat = outputs.heartbeat;
    return outputs;
}

static void init(Bench *bench)
{
    *bench = (Bench) {
        .supply_mv = 5000,
        .level_mv = {1667, 1667, 1667, 1667},
        .scan_mask = ALL_CHANNELS,
        .scan_supply = true,
    };
    bd4n_monitor_init(&bench->monitor);
}

static void advance_to(Bench *bench, uint64_t end)
{
    assert(end >= bench->now);
    while (bench->next_scan <= end) {
        if (bench->next_scan >= bench->now) {
            bench->now = bench->next_scan;
            if (bench->scan_supply) {
                bd4n_monitor_supply(&bench->monitor, bench->now, bench->supply_mv);
            }
            for (unsigned channel = 0; channel < BD4N_CHANNELS; ++channel) {
                if (bench->scan_mask & (1u << channel)) {
                    bd4n_monitor_channel(&bench->monitor, bench->now, channel,
                                         bench->level_mv[channel]);
                }
            }
            read_outputs(bench);
        }
        bench->next_scan += SCAN_INTERVAL_US;
    }
    bench->now = end;
    read_outputs(bench);
}

static void half(Bench *bench, Bd4nPolarity polarity, unsigned duration)
{
    bd4n_monitor_polarity(&bench->monitor, bench->now, polarity);
    read_outputs(bench);
    advance_to(bench, bench->now + duration);
}

static void bit(Bench *bench, bool one)
{
    unsigned width = one ? HALF_ONE_US : HALF_ZERO_US;
    half(bench, BD4N_POSITIVE, width);
    half(bench, BD4N_NEGATIVE, width);
}

static void packet(Bench *bench, uint8_t checksum)
{
    const uint8_t data[] = {0xff, 0x00, checksum};
    for (unsigned i = 0; i < 14; ++i) {
        bit(bench, true);
    }
    for (unsigned i = 0; i < sizeof data; ++i) {
        bit(bench, false);
        for (unsigned mask = 0x80; mask != 0; mask >>= 1) {
            bit(bench, (data[i] & mask) != 0);
        }
    }
    bit(bench, true);
}

static void drive_packets(Bench *bench, uint64_t duration, uint8_t checksum)
{
    uint64_t end = bench->now + duration;
    while (bench->now < end) {
        packet(bench, checksum);
    }
}

static void ready(Bench *bench)
{
    init(bench);
    drive_packets(bench, 250000, 0xff);
    Bd4nOutputs outputs = read_outputs(bench);
    assert(outputs.valid);
    assert(outputs.clear == ALL_CHANNELS);
}

static void startup_requires_adc_and_two_good_packets(void)
{
    Bench bench;
    init(&bench);
    assert(!read_outputs(&bench).valid);
    advance_to(&bench, 120000);
    assert(!read_outputs(&bench).valid);
    packet(&bench, 0xff);
    assert(!read_outputs(&bench).valid);

    init(&bench);
    for (unsigned i = 0; i < 40; ++i) {
        packet(&bench, 0xff);
        packet(&bench, 0xfe);
        assert(!read_outputs(&bench).valid);
    }

    init(&bench);
    bench.scan_mask = 0;
    drive_packets(&bench, 250000, 0xff);
    assert(!read_outputs(&bench).valid);
    bench.scan_mask = ALL_CHANNELS;
    drive_packets(&bench, 250000, 0xff);
    assert(read_outputs(&bench).clear == ALL_CHANNELS);
}

static void rail_dropout_latches_invalid_through_reacquisition(void)
{
    Bench bench;
    ready(&bench);
    advance_to(&bench, bench.now + 12001);
    assert(!read_outputs(&bench).valid);
    drive_packets(&bench, 50000, 0xff);
    assert(!read_outputs(&bench).valid);
    drive_packets(&bench, 200000, 0xff);
    assert(read_outputs(&bench).clear == ALL_CHANNELS);

    bd4n_monitor_dcc_fault(&bench.monitor, bench.now);
    assert(!read_outputs(&bench).valid);
    drive_packets(&bench, 200000, 0xff);
    assert(read_outputs(&bench).clear == ALL_CHANNELS);
}

static void stuck_polarity_and_bad_checksums_cannot_sustain_proof(void)
{
    Bench bench;
    ready(&bench);
    for (unsigned i = 0; i < 220; ++i) {
        half(&bench, BD4N_POSITIVE, HALF_ONE_US);
    }
    assert(!read_outputs(&bench).valid);

    /* A continuous 60 Hz square wave alternates within the edge timeout. */
    ready(&bench);
    for (unsigned i = 0; i < 5; ++i) {
        half(&bench, BD4N_POSITIVE, 8333);
        half(&bench, BD4N_NEGATIVE, 8333);
    }
    assert(!read_outputs(&bench).valid);

    ready(&bench);
    drive_packets(&bench, 65000, 0xfe);
    assert(!read_outputs(&bench).valid);
    drive_packets(&bench, 250000, 0xff);
    assert(read_outputs(&bench).clear == ALL_CHANNELS);
}

static void bad_lead_affects_only_its_pair_and_holds_across_a_brief_repair(void)
{
    Bench bench;
    ready(&bench);
    /* The other three detector pairs continue to present valid clear evidence. */
    bench.level_mv[0] = 0;
    packet(&bench, 0xff);
    Bd4nOutputs outputs = read_outputs(&bench);
    assert(outputs.valid);
    assert(outputs.clear == (ALL_CHANNELS & ~1u));
    assert((outputs.occupied & 1u) == 0);

    bench.level_mv[0] = 1667;
    drive_packets(&bench, 50000, 0xff);
    outputs = read_outputs(&bench);
    assert(outputs.valid);
    assert(outputs.clear == (ALL_CHANNELS & ~1u));
    drive_packets(&bench, 200000, 0xff);
    assert(read_outputs(&bench).clear == ALL_CHANNELS);
}

static void occupied_is_immediate_while_clear_needs_fresh_stable_samples(void)
{
    Bench bench;
    ready(&bench);
    advance_to(&bench, bench.now + 1);
    bench.level_mv[0] = 2400;
    bd4n_monitor_channel(&bench.monitor, bench.now, 0, bench.level_mv[0]);
    Bd4nOutputs outputs = read_outputs(&bench);
    assert((outputs.clear & 1u) == 0);
    assert((outputs.occupied & 1u) != 0);

    advance_to(&bench, bench.now + 1);
    bench.level_mv[0] = 1667;
    for (unsigned i = 0; i < 100; ++i) {
        bd4n_monitor_channel(&bench.monitor, bench.now, 0, bench.level_mv[0]);
    }
    assert((read_outputs(&bench).clear & 1u) == 0);
    drive_packets(&bench, 65000, 0xff);
    assert((read_outputs(&bench).clear & 1u) == 0);
    drive_packets(&bench, 30000, 0xff);
    assert(read_outputs(&bench).clear == ALL_CHANNELS);
}

static void invalid_supply_and_adc_failures_drop_outputs(void)
{
    Bench boundary;
    init(&boundary);
    boundary.supply_mv = 4800;
    boundary.level_mv[0] = 1392; /* 29% of measured supply */
    boundary.level_mv[1] = 1776; /* 37% */
    boundary.level_mv[2] = 2064; /* 43% */
    boundary.level_mv[3] = 2544; /* 53% */
    drive_packets(&boundary, 250000, 0xff);
    Bd4nOutputs levels = read_outputs(&boundary);
    assert(levels.valid);
    assert(levels.clear == 0x03u);
    assert(levels.occupied == 0x0cu);
    boundary.level_mv[1] += 1;
    boundary.level_mv[2] -= 1;
    packet(&boundary, 0xff);
    levels = read_outputs(&boundary);
    assert(levels.clear == 0x01u);
    assert(levels.occupied == 0x08u);

    const int32_t bad_supply[] = {4749, 5251};
    for (unsigned i = 0; i < sizeof bad_supply / sizeof bad_supply[0]; ++i) {
        Bench bench;
        ready(&bench);
        bench.supply_mv = bad_supply[i];
        advance_to(&bench, bench.now + 1);
        bd4n_monitor_supply(&bench.monitor, bench.now, bench.supply_mv);
        assert(!read_outputs(&bench).valid);
        bench.supply_mv = 5000;
        drive_packets(&bench, 50000, 0xff);
        assert(!read_outputs(&bench).valid);
        drive_packets(&bench, 200000, 0xff);
        assert(read_outputs(&bench).clear == ALL_CHANNELS);
    }

    Bench bench;
    ready(&bench);
    bd4n_monitor_adc_fault(&bench.monitor, bench.now);
    assert(!read_outputs(&bench).valid);
    drive_packets(&bench, 200000, 0xff);
    assert(read_outputs(&bench).clear == ALL_CHANNELS);
    /* Keeping the other three ADC inputs fresh cannot mask a missing fourth. */
    bench.scan_mask = ALL_CHANNELS & ~1u;
    drive_packets(&bench, ADC_MAX_AGE_US + 1u, 0xff);
    assert(!read_outputs(&bench).valid);
    uint64_t delayed_sample = bench.now - ADC_MAX_AGE_US - 1u;
    bd4n_monitor_channel(&bench.monitor, delayed_sample, 0, 1667);
    assert(!read_outputs(&bench).valid);
}

static void heartbeat_requires_progress_and_long_scheduler_gaps_drop_outputs(void)
{
    Bench bench;
    ready(&bench);
    drive_packets(&bench, 375000, 0xff);
    assert(bench.heartbeat_edge_count >= 3);
    for (unsigned i = 1; i < bench.heartbeat_edge_count; ++i) {
        uint64_t delta = bench.heartbeat_edges[i] - bench.heartbeat_edges[i - 1];
        /* At most one DCC half-bit between simulated evaluations of the output. */
        assert(delta >= HEARTBEAT_HALF_PERIOD_US - HALF_ZERO_US);
        assert(delta <= HEARTBEAT_HALF_PERIOD_US + HALF_ZERO_US);
    }

    /* Skip all GPIO, ADC and output calls to model a stopped scheduler. */
    bench.now += 400000;
    assert(!read_outputs(&bench).valid);
    advance_to(&bench, bench.now);
    assert(!read_outputs(&bench).valid);
    drive_packets(&bench, 50000, 0xff);
    assert(!read_outputs(&bench).valid);
}

int main(void)
{
    startup_requires_adc_and_two_good_packets();
    rail_dropout_latches_invalid_through_reacquisition();
    stuck_polarity_and_bad_checksums_cannot_sustain_proof();
    bad_lead_affects_only_its_pair_and_holds_across_a_brief_repair();
    occupied_is_immediate_while_clear_needs_fresh_stable_samples();
    invalid_supply_and_adc_failures_drop_outputs();
    heartbeat_requires_progress_and_long_scheduler_gaps_drop_outputs();
    puts("7 BD4N monitor offline scenarios passed");
    return 0;
}
