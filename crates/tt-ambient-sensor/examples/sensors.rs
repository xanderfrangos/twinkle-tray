//! Prints the ambient light sensors and the lux value, as the Node module's
//! `test.js` does, with how long each call took. Run it a few rounds to see
//! the first call (which starts the worker) against later ones:
//!
//! ```text
//! cargo run -p tt-ambient-sensor --example sensors [rounds]
//! ```

use std::time::Instant;

fn main() {
    let rounds: u32 = std::env::args()
        .nth(1)
        .and_then(|n| n.parse().ok())
        .unwrap_or(3);
    for round in 1..=rounds {
        let start = Instant::now();
        let sensors = tt_ambient_sensor::get_ambient_light_sensors();
        let sensors_ms = start.elapsed().as_secs_f64() * 1000.0;

        let start = Instant::now();
        let lux = tt_ambient_sensor::get_lux_value();
        let lux_ms = start.elapsed().as_secs_f64() * 1000.0;

        println!("round {round}");
        match sensors {
            Ok(sensors) if sensors.is_empty() => {
                println!("  getAmbientLightSensors ({sensors_ms:.2} ms): none")
            }
            Ok(sensors) => {
                println!("  getAmbientLightSensors ({sensors_ms:.2} ms):");
                for sensor in sensors {
                    println!("    {sensor:?}");
                }
            }
            Err(e) => println!("  getAmbientLightSensors ({sensors_ms:.2} ms): error: {e}"),
        }
        match lux {
            Ok(Some(lux)) => println!("  getLuxValue ({lux_ms:.2} ms): {lux}"),
            Ok(None) => println!("  getLuxValue ({lux_ms:.2} ms): null"),
            Err(e) => println!("  getLuxValue ({lux_ms:.2} ms): error: {e}"),
        }
    }
}
