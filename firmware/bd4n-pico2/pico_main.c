/* SPDX-License-Identifier: GPL-3.0-only */
#include "monitor.h"

#include "hardware/adc.h"
#include "hardware/gpio.h"
#include "hardware/i2c.h"
#include "hardware/irq.h"
#include "hardware/sync.h"
#include "hardware/watchdog.h"
#include "pico/stdlib.h"

enum {
    POSITIVE_INPUT_PIN = 2,
    NEGATIVE_INPUT_PIN = 3,
    ADC_SDA_PIN = 4,
    ADC_SCL_PIN = 5,
    FIRST_CLEAR_PIN = 6,
    VALIDITY_PIN = 14,
    HEARTBEAT_PIN = 15,
    VBUS_DIVIDER_PIN = 26,
    VBUS_ADC_CHANNEL = 0,
    EDGE_QUEUE_SIZE = 64,
    WATCHDOG_MS = 100,

    I2C_BAUD = 100000,
    I2C_TRANSACTION_US = 1200,
    ADS_ADDRESS = 0x48,
    ADS_CONVERSION_REGISTER = 0,
    ADS_CONFIG_REGISTER = 1,
    ADS_CONFIG_OS = 1u << 15,
    ADS_CONFIG_MUX_SHIFT = 12,
    ADS_CONFIG_PGA_4096_MV = 1u << 9,
    ADS_CONFIG_SINGLE_SHOT = 1u << 8,
    ADS_CONFIG_475_SPS = 6u << 5,
    ADS_CONFIG_DISABLE_COMP = 3,
    ADS_CONVERSION_US = 6500,
    ADS_STATUS_POLL_US = 200,
    ADC_RETRY_US = 20000,
    VBUS_SAMPLE_US = 1000,
    VBUS_CONVERSION_US = 100,
};

#define POLARITY_INPUT_MASK ((UINT32_C(1) << POSITIVE_INPUT_PIN) | (UINT32_C(1) << NEGATIVE_INPUT_PIN))
#define OUTPUT_MASK ((UINT32_C(1) << (HEARTBEAT_PIN + 1)) - (UINT32_C(1) << FIRST_CLEAR_PIN))

typedef struct {
    uint64_t at_us;
    Bd4nPolarity polarity;
} PolarityEdge;

typedef struct {
    uint64_t started_us;
    uint64_t next_action_us;
    unsigned channel;
    bool waiting_for_conversion;
    bool saw_busy;
} AdsScan;

static Bd4nMonitor monitor;
static volatile PolarityEdge edges[EDGE_QUEUE_SIZE];
static volatile unsigned next_edge;
static volatile unsigned queued_until;
static volatile bool edge_fault;

static void capture_polarity(void) {
    const bool positive = (gpio_get_irq_event_mask(POSITIVE_INPUT_PIN) & GPIO_IRQ_EDGE_FALL) != 0;
    const bool negative = (gpio_get_irq_event_mask(NEGATIVE_INPUT_PIN) & GPIO_IRQ_EDGE_FALL) != 0;
    const uint64_t now = time_us_64();

    if (positive) {
        gpio_acknowledge_irq(POSITIVE_INPUT_PIN, GPIO_IRQ_EDGE_FALL);
    }
    if (negative) {
        gpio_acknowledge_irq(NEGATIVE_INPUT_PIN, GPIO_IRQ_EDGE_FALL);
    }
    if ((!positive && !negative) || edge_fault) {
        return;
    }

    const unsigned next = (queued_until + 1) % EDGE_QUEUE_SIZE;
    if ((positive && negative) || gpio_get(positive ? POSITIVE_INPUT_PIN : NEGATIVE_INPUT_PIN)
        || next == next_edge) {
        // The ordering of coalesced interrupts cannot restore credible timing.
        edge_fault = true;
        return;
    }

    edges[queued_until] = (PolarityEdge){
        .at_us = now,
        .polarity = positive ? BD4N_POSITIVE : BD4N_NEGATIVE,
    };
    queued_until = next;
}

static void process_polarity(void) {
    // Limit the work even when an input is generating interrupts continuously.
    for (unsigned count = 0; count < EDGE_QUEUE_SIZE; ++count) {
        const uint32_t interrupts = save_and_disable_interrupts();
        if (edge_fault) {
            next_edge = queued_until;
            edge_fault = false;
            const uint64_t now = time_us_64();
            restore_interrupts(interrupts);
            bd4n_monitor_dcc_fault(&monitor, now);
            return;
        }
        if (next_edge == queued_until) {
            restore_interrupts(interrupts);
            return;
        }
        const PolarityEdge edge = edges[next_edge];
        next_edge = (next_edge + 1) % EDGE_QUEUE_SIZE;
        restore_interrupts(interrupts);
        bd4n_monitor_polarity(&monitor, edge.at_us, edge.polarity);
    }
}

static void publish_outputs(Bd4nOutputs outputs) {
    uint32_t pins = 0;
    if (outputs.valid && (outputs.clear & outputs.occupied) == 0) {
        for (unsigned channel = 0; channel < BD4N_CHANNELS; ++channel) {
            const uint32_t clear_pin = UINT32_C(1) << (FIRST_CLEAR_PIN + 2 * channel);
            if ((outputs.clear & (1u << channel)) != 0) {
                pins |= clear_pin;
            }
            if ((outputs.occupied & (1u << channel)) != 0) {
                pins |= clear_pin << 1;
            }
        }
        pins |= UINT32_C(1) << VALIDITY_PIN;
        if (outputs.heartbeat) {
            pins |= UINT32_C(1) << HEARTBEAT_PIN;
        }
    }

    // Keep a fault noticed during publication from exposing a positive assertion.
    const uint32_t interrupts = save_and_disable_interrupts();
    gpio_put_masked(OUTPUT_MASK, edge_fault ? 0 : pins);
    restore_interrupts(interrupts);
}

static bool write_ads_config(uint16_t config) {
    const uint8_t bytes[] = {ADS_CONFIG_REGISTER, (uint8_t)(config >> 8), (uint8_t)config};
    return i2c_write_timeout_us(i2c0, ADS_ADDRESS, bytes, sizeof(bytes), false, I2C_TRANSACTION_US)
        == (int)sizeof(bytes);
}

static bool read_ads_register(uint8_t address, uint16_t *value) {
    const absolute_time_t deadline = make_timeout_time_us(I2C_TRANSACTION_US);
    uint8_t bytes[2];
    if (i2c_write_blocking_until(i2c0, ADS_ADDRESS, &address, 1, true, deadline) != 1
        || i2c_read_blocking_until(i2c0, ADS_ADDRESS, bytes, sizeof(bytes), false, deadline)
            != (int)sizeof(bytes)) {
        return false;
    }
    *value = (uint16_t)(((uint16_t)bytes[0] << 8) | bytes[1]);
    return true;
}

static void adc_fault(AdsScan *scan) {
    bd4n_monitor_adc_fault(&monitor, time_us_64());
    gpio_put_masked(OUTPUT_MASK, 0);
    // Reset the controller to discard a pending repeated start after a failed transfer.
    i2c_deinit(i2c0);
    i2c_init(i2c0, I2C_BAUD);
    *scan = (AdsScan){.next_action_us = time_us_64() + ADC_RETRY_US};
}

static void service_ads(AdsScan *scan, uint64_t now) {
    if (now < scan->next_action_us) {
        return;
    }
    const uint16_t config = (uint16_t)(((4u + scan->channel) << ADS_CONFIG_MUX_SHIFT)
            | ADS_CONFIG_PGA_4096_MV | ADS_CONFIG_SINGLE_SHOT | ADS_CONFIG_475_SPS
            | ADS_CONFIG_DISABLE_COMP);
    if (!scan->waiting_for_conversion) {
        if (!write_ads_config((uint16_t)(config | ADS_CONFIG_OS))) {
            adc_fault(scan);
            return;
        }
        scan->started_us = now;
        scan->waiting_for_conversion = true;
        scan->saw_busy = false;
        return;
    }

    uint16_t status;
    if (now - scan->started_us >= ADS_CONVERSION_US
        || !read_ads_register(ADS_CONFIG_REGISTER, &status)
        || (status & ~ADS_CONFIG_OS) != config) {
        adc_fault(scan);
        return;
    }
    if ((status & ADS_CONFIG_OS) == 0) {
        scan->saw_busy = true;
        scan->next_action_us = time_us_64() + ADS_STATUS_POLL_US;
        return;
    }

    uint16_t raw;
    if (!scan->saw_busy || !read_ads_register(ADS_CONVERSION_REGISTER, &raw)) {
        // An already-ready status cannot prove this channel was just converted.
        adc_fault(scan);
        return;
    }
    const uint64_t finished = time_us_64();
    if (finished - scan->started_us >= ADS_CONVERSION_US) {
        adc_fault(scan);
        return;
    }
    const int32_t code = raw <= INT16_MAX ? (int32_t)raw : (int32_t)raw - 65536;
    // At ±4.096 V an ADS1115 code is 125 µV.
    bd4n_monitor_channel(&monitor, finished, scan->channel, code / 8);
    scan->channel = (scan->channel + 1) % BD4N_CHANNELS;
    scan->waiting_for_conversion = false;
}

static bool read_supply_mv(int32_t *millivolts) {
    const absolute_time_t deadline = make_timeout_time_us(VBUS_CONVERSION_US);
    if ((adc_hw->cs & ADC_CS_READY_BITS) == 0) {
        return false;
    }
    hw_set_bits(&adc_hw->cs, ADC_CS_START_ONCE_BITS);
    while ((adc_hw->cs & ADC_CS_READY_BITS) == 0) {
        if (time_reached(deadline)) {
            return false;
        }
        tight_loop_contents();
    }
    if ((adc_hw->cs & ADC_CS_ERR_BITS) != 0) {
        return false;
    }

    // GP26 measures VBUS through a 2:1 divider. Verify the divider and the nominal ADC reference on the bench.
    const uint32_t raw = adc_hw->result & ADC_RESULT_BITS;
    *millivolts = (int32_t)((raw * 6600u + 2048u) / 4096u);
    return true;
}

int main(void) {
    gpio_init_mask(OUTPUT_MASK);
    gpio_put_masked(OUTPUT_MASK, 0);
    for (unsigned pin = FIRST_CLEAR_PIN; pin <= HEARTBEAT_PIN; ++pin) {
        gpio_disable_pulls(pin);
        gpio_set_input_enabled(pin, false);
    }
    gpio_set_dir_out_masked(OUTPUT_MASK);
    watchdog_enable(WATCHDOG_MS, false);

    bd4n_monitor_init(&monitor);
    gpio_init_mask(POLARITY_INPUT_MASK);
    gpio_disable_pulls(POSITIVE_INPUT_PIN);
    gpio_disable_pulls(NEGATIVE_INPUT_PIN);
    gpio_add_raw_irq_handler_masked(POLARITY_INPUT_MASK, capture_polarity);
    gpio_set_irq_enabled(POSITIVE_INPUT_PIN, GPIO_IRQ_EDGE_FALL, true);
    gpio_set_irq_enabled(NEGATIVE_INPUT_PIN, GPIO_IRQ_EDGE_FALL, true);
    irq_set_enabled(IO_IRQ_BANK0, true);

    i2c_init(i2c0, I2C_BAUD);
    gpio_set_function(ADC_SDA_PIN, GPIO_FUNC_I2C);
    gpio_set_function(ADC_SCL_PIN, GPIO_FUNC_I2C);
    gpio_disable_pulls(ADC_SDA_PIN);
    gpio_disable_pulls(ADC_SCL_PIN);
    adc_init();
    adc_gpio_init(VBUS_DIVIDER_PIN);
    adc_select_input(VBUS_ADC_CHANNEL);

    AdsScan scan = {0};
    uint64_t next_supply_us = 0;
    for (;;) {
        process_polarity();
        const uint64_t now = time_us_64();
        if (now >= next_supply_us) {
            int32_t supply_mv;
            if (read_supply_mv(&supply_mv)) {
                bd4n_monitor_supply(&monitor, time_us_64(), supply_mv);
            } else {
                adc_fault(&scan);
            }
            next_supply_us = time_us_64() + VBUS_SAMPLE_US;
        }
        publish_outputs(bd4n_monitor_outputs(&monitor, time_us_64()));
        service_ads(&scan, time_us_64());
        process_polarity();
        publish_outputs(bd4n_monitor_outputs(&monitor, time_us_64()));
        watchdog_update();
        tight_loop_contents();
    }
}
