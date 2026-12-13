/* SPDX-License-Identifier: GPL-3.0-only */
#include "monitor.h"

#include <string.h>

enum {
    ADC_MAX_AGE_US = 25000,
    CLEAR_DWELL_US = 80000,
    FAULT_DWELL_US = 100000,
    HEARTBEAT_HALF_PERIOD_US = 125000,
    SUPPLY_MIN_MV = 4750,
    SUPPLY_MAX_MV = 5250,

    DCC_ONE_MIN_US = 48,
    DCC_ONE_MAX_US = 68,
    DCC_ZERO_MIN_US = 85,
    DCC_ZERO_MAX_US = 10000,
    DCC_ZERO_BIT_MAX_US = 12000,
    DCC_EDGE_MAX_AGE_US = 12000,
    DCC_PACKET_MAX_AGE_US = 60000,
    DCC_PREAMBLE_HALVES = 20,
    DCC_MIN_PACKET_BYTES = 3,
    DCC_MAX_PACKET_BYTES = 6,
    DCC_REQUIRED_PACKETS = 2,
};

static bool fresh(uint64_t now, uint64_t at, uint64_t max_age) {
    return now >= at && now - at < max_age;
}

static bool elapsed(uint64_t now, uint64_t at, uint64_t duration) {
    return now >= at && now - at >= duration;
}

void bd4n_monitor_init(Bd4nMonitor *monitor) {
    *monitor = (Bd4nMonitor){0};
}

void bd4n_monitor_adc_fault(Bd4nMonitor *monitor, uint64_t now_us) {
    monitor->dcc.confirmed_packets = 0;
    monitor->supply_seen = false;
    memset(monitor->channels, 0, sizeof(monitor->channels));
    if (!monitor->faulted || now_us > monitor->fault_at) {
        monitor->fault_at = now_us;
    }
    monitor->faulted = true;
    monitor->heartbeat_running = false;
}

void bd4n_monitor_dcc_fault(Bd4nMonitor *monitor, uint64_t now_us) {
    monitor->dcc = (Bd4nDcc){0};
    bd4n_monitor_adc_fault(monitor, now_us);
}

static bool short_half(uint64_t width) {
    return width >= DCC_ONE_MIN_US && width <= DCC_ONE_MAX_US;
}

static bool long_half(uint64_t width) {
    return width >= DCC_ZERO_MIN_US && width <= DCC_ZERO_MAX_US;
}

static bool dcc_expired(const Bd4nDcc *dcc, uint64_t now) {
    return (dcc->edge_seen && !fresh(now, dcc->last_edge_at, DCC_EDGE_MAX_AGE_US)) ||
           (dcc->confirmed_packets != 0 &&
            !fresh(now, dcc->last_packet_at, DCC_PACKET_MAX_AGE_US));
}

/* The zero start bit following the preamble has already been located. The
 * following pairs give MSB-first bytes, zero separators and a one end bit. */
static bool packet_bit(Bd4nDcc *dcc, bool one, uint64_t now) {
    if (dcc->bit_count < 8) {
        dcc->byte = (uint8_t)((dcc->byte << 1) | one);
        if (++dcc->bit_count == 8) {
            dcc->checksum ^= dcc->byte;
            ++dcc->byte_count;
        }
        return true;
    }

    if (!one) {
        if (dcc->byte_count == DCC_MAX_PACKET_BYTES) {
            return false;
        }
        dcc->bit_count = 0;
        dcc->byte = 0;
        return true;
    }

    if (dcc->byte_count < DCC_MIN_PACKET_BYTES || dcc->checksum != 0) {
        return false;
    }
    if (dcc->confirmed_packets < DCC_REQUIRED_PACKETS) {
        ++dcc->confirmed_packets;
    }
    dcc->last_packet_at = now;
    dcc->in_packet = false;
    /* The end bit can count towards the next preamble. */
    dcc->preamble_halves = 2;
    return true;
}

static bool receive_half(Bd4nDcc *dcc, uint16_t width, uint64_t now) {
    const bool one = short_half(width);
    if (!dcc->in_packet) {
        if (!one && dcc->preamble_halves == DCC_PREAMBLE_HALVES) {
            dcc->in_packet = true;
            dcc->first_half_width = width;
            dcc->byte_count = 0;
            dcc->bit_count = 0;
            dcc->byte = 0;
            dcc->checksum = 0;
            /* Keep the saturated preamble count until the start bit is complete. */
        } else if (one) {
            if (dcc->preamble_halves < DCC_PREAMBLE_HALVES) {
                ++dcc->preamble_halves;
            }
        } else {
            dcc->preamble_halves = 0;
        }
        return true;
    }

    if (dcc->first_half_width == 0) {
        dcc->first_half_width = width;
        return true;
    }
    const unsigned first = dcc->first_half_width;
    dcc->first_half_width = 0;
    if (short_half(first) != one || (!one && first + width > DCC_ZERO_BIT_MAX_US)) {
        return false;
    }
    if (dcc->preamble_halves != 0) {
        dcc->preamble_halves = 0;
        return true;
    }
    return packet_bit(dcc, one, now);
}

void bd4n_monitor_polarity(Bd4nMonitor *monitor, uint64_t now_us, Bd4nPolarity polarity) {
    Bd4nDcc *dcc = &monitor->dcc;
    if (polarity != BD4N_POSITIVE && polarity != BD4N_NEGATIVE) {
        bd4n_monitor_dcc_fault(monitor, now_us);
        return;
    }
    if (dcc->edge_seen) {
        const uint64_t width = now_us - dcc->last_edge_at;
        if (dcc_expired(dcc, now_us) || polarity == dcc->polarity ||
            (!short_half(width) && !long_half(width)) ||
            !receive_half(dcc, (uint16_t)width, now_us)) {
            bd4n_monitor_dcc_fault(monitor, now_us);
        }
    }
    dcc->last_edge_at = now_us;
    dcc->polarity = polarity;
    dcc->edge_seen = true;
}

void bd4n_monitor_supply(Bd4nMonitor *monitor, uint64_t now_us, int32_t supply_mv) {
    if (monitor->supply_seen && now_us < monitor->supply_at) {
        bd4n_monitor_adc_fault(monitor, now_us);
        return;
    }
    if (supply_mv < SUPPLY_MIN_MV || supply_mv > SUPPLY_MAX_MV) {
        bd4n_monitor_adc_fault(monitor, now_us);
        return;
    }
    if (monitor->supply_seen) {
        if (now_us == monitor->supply_at) {
            return;
        }
        if (!fresh(now_us, monitor->supply_at, ADC_MAX_AGE_US)) {
            bd4n_monitor_adc_fault(monitor, now_us);
        }
    }
    monitor->supply_seen = true;
    monitor->supply_at = now_us;
    monitor->supply_mv = supply_mv;
}

static Bd4nBlockState classify(int32_t measured_mv, int32_t supply_mv) {
    const int64_t scaled = (int64_t)measured_mv * 100;
    if (scaled >= 29 * supply_mv && scaled <= 37 * supply_mv) {
        return BD4N_CLEAR;
    }
    if (scaled >= 43 * supply_mv && scaled <= 53 * supply_mv) {
        return BD4N_OCCUPIED;
    }
    return BD4N_UNKNOWN;
}

void bd4n_monitor_channel(Bd4nMonitor *monitor, uint64_t now_us, unsigned channel, int32_t level_mv) {
    if (channel >= BD4N_CHANNELS || !monitor->supply_seen ||
        !fresh(now_us, monitor->supply_at, ADC_MAX_AGE_US)) {
        bd4n_monitor_adc_fault(monitor, now_us);
        return;
    }

    Bd4nChannel *input = &monitor->channels[channel];
    if (input->sampled) {
        if (now_us == input->sampled_at) {
            return;
        }
        if (!fresh(now_us, input->sampled_at, ADC_MAX_AGE_US)) {
            bd4n_monitor_adc_fault(monitor, now_us);
            return;
        }
    }
    input->sampled = true;
    input->sampled_at = now_us;
    switch (classify(level_mv, monitor->supply_mv)) {
    case BD4N_CLEAR:
        if (!input->clear_candidate) {
            input->clear_candidate = true;
            input->clear_since = now_us;
        }
        if (elapsed(now_us, input->clear_since, CLEAR_DWELL_US)) {
            input->state = BD4N_CLEAR;
        }
        break;
    case BD4N_OCCUPIED:
        input->clear_candidate = false;
        input->state = BD4N_OCCUPIED;
        break;
    case BD4N_UNKNOWN:
        input->clear_candidate = false;
        input->state = BD4N_UNKNOWN;
        input->faulted = true;
        input->fault_at = now_us;
        break;
    }
}

Bd4nOutputs bd4n_monitor_outputs(Bd4nMonitor *monitor, uint64_t now_us) {
    Bd4nOutputs outputs = {0};
    if (dcc_expired(&monitor->dcc, now_us)) {
        bd4n_monitor_dcc_fault(monitor, now_us);
    }
    if (monitor->supply_seen && !fresh(now_us, monitor->supply_at, ADC_MAX_AGE_US)) {
        bd4n_monitor_adc_fault(monitor, now_us);
    }

    bool all_inputs_seen = monitor->supply_seen;
    for (unsigned i = 0; i < BD4N_CHANNELS; ++i) {
        const Bd4nChannel *input = &monitor->channels[i];
        if (input->sampled && !fresh(now_us, input->sampled_at, ADC_MAX_AGE_US)) {
            bd4n_monitor_adc_fault(monitor, now_us);
            return outputs;
        }
        all_inputs_seen &= input->sampled;
    }
    if (!all_inputs_seen || monitor->dcc.confirmed_packets < DCC_REQUIRED_PACKETS ||
        (monitor->faulted && !elapsed(now_us, monitor->fault_at, FAULT_DWELL_US))) {
        monitor->heartbeat_running = false;
        return outputs;
    }

    outputs.valid = true;
    if (!monitor->heartbeat_running) {
        monitor->heartbeat_running = true;
        monitor->heartbeat_started_at = now_us;
    }
    outputs.heartbeat = ((now_us - monitor->heartbeat_started_at) / HEARTBEAT_HALF_PERIOD_US) % 2 != 0;
    for (unsigned i = 0; i < BD4N_CHANNELS; ++i) {
        const Bd4nChannel *input = &monitor->channels[i];
        if (input->faulted && !elapsed(now_us, input->fault_at, FAULT_DWELL_US)) {
            continue;
        }
        if (input->state == BD4N_CLEAR) {
            outputs.clear |= (uint8_t)(1u << i);
        } else if (input->state == BD4N_OCCUPIED) {
            outputs.occupied |= (uint8_t)(1u << i);
        }
    }
    return outputs;
}
