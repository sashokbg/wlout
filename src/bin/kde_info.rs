use std::collections::HashMap;
use wayland_client::{
    backend::ObjectId,
    event_created_child,
    protocol::wl_registry,
    Connection, Dispatch, Proxy, QueueHandle,
};
use wayland_protocols_plasma::output_device::v2::client::{
    kde_output_device_mode_v2::{self, KdeOutputDeviceModeV2},
    kde_output_device_v2::{self, KdeOutputDeviceV2},
};

struct ModeInfo {
    width: i32,
    height: i32,
    rate: i32,
    is_preferred: bool,
    is_current: bool,
}

struct DeviceInfo {
    name: Option<String>,
    make: Option<String>,
    model: Option<String>,
    physical_width: i32,
    physical_height: i32,
    position_x: i32,
    position_y: i32,
    enabled: bool,
    scale: f64,
    serial: Option<String>,
    modes: HashMap<ObjectId, ModeInfo>,
}

struct AppState {
    devices: HashMap<ObjectId, DeviceInfo>,
    pending: usize,
    done: usize,
}

impl Dispatch<wl_registry::WlRegistry, ()> for AppState {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let wl_registry::Event::Global { name, interface, version } = event else { return };
        if interface == "kde_output_device_v2" {
            let proxy = registry.bind::<KdeOutputDeviceV2, _, _>(name, version.min(8), qh, ());
            state.devices.insert(
                proxy.id(),
                DeviceInfo {
                    name: None,
                    make: None,
                    model: None,
                    physical_width: 0,
                    physical_height: 0,
                    position_x: 0,
                    position_y: 0,
                    enabled: false,
                    scale: 1.0,
                    serial: None,
                    modes: HashMap::new(),
                },
            );
            state.pending += 1;
        }
    }
}

impl Dispatch<KdeOutputDeviceV2, ()> for AppState {
    fn event(
        state: &mut Self,
        proxy: &KdeOutputDeviceV2,
        event: kde_output_device_v2::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if matches!(&event, kde_output_device_v2::Event::Done) {
            state.done += 1;
            return;
        }
        let Some(device) = state.devices.get_mut(&proxy.id()) else { return };
        match event {
            kde_output_device_v2::Event::Geometry {
                x,
                y,
                physical_width,
                physical_height,
                make,
                model,
                ..
            } => {
                device.position_x = x;
                device.position_y = y;
                device.physical_width = physical_width;
                device.physical_height = physical_height;
                device.make = Some(make);
                device.model = Some(model);
            }
            kde_output_device_v2::Event::Name { name } => device.name = Some(name),
            kde_output_device_v2::Event::Enabled { enabled } => device.enabled = enabled != 0,
            kde_output_device_v2::Event::Scale { factor } => device.scale = factor.into(),
            kde_output_device_v2::Event::SerialNumber { serialNumber } => {
                device.serial = Some(serialNumber);
            }
            kde_output_device_v2::Event::Mode { mode } => {
                device.modes.insert(
                    mode.id(),
                    ModeInfo { width: 0, height: 0, rate: 0, is_preferred: false, is_current: false },
                );
            }
            kde_output_device_v2::Event::CurrentMode { mode } => {
                if let Some(m) = device.modes.get_mut(&mode.id()) {
                    m.is_current = true;
                }
            }
            _ => {}
        }
    }

    event_created_child!(AppState, KdeOutputDeviceV2, [
        kde_output_device_v2::EVT_MODE_OPCODE => (KdeOutputDeviceModeV2, ()),
    ]);
}

impl Dispatch<KdeOutputDeviceModeV2, ()> for AppState {
    fn event(
        state: &mut Self,
        proxy: &KdeOutputDeviceModeV2,
        event: kde_output_device_mode_v2::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        for device in state.devices.values_mut() {
            let Some(mode) = device.modes.get_mut(&proxy.id()) else { continue };
            match event {
                kde_output_device_mode_v2::Event::Size { width, height } => {
                    mode.width = width;
                    mode.height = height;
                }
                kde_output_device_mode_v2::Event::Refresh { refresh } => {
                    mode.rate = refresh / 1000;
                }
                kde_output_device_mode_v2::Event::Preferred => mode.is_preferred = true,
                _ => {}
            }
            return;
        }
    }
}

fn print_device(device: &DeviceInfo) {
    let current_mode = device.modes.values().find(|m| m.is_current);
    let mode_str = current_mode
        .map(|m| format!("{}x{}@{}", m.width, m.height, m.rate))
        .unwrap_or_else(|| "N/A".to_owned());

    println!("Name:          {}", device.name.as_deref().unwrap_or("N/A"));
    println!("Enabled:       {}", device.enabled);
    println!("Current mode:  {}", mode_str);
    println!("Make:          {}", device.make.as_deref().unwrap_or("N/A"));
    println!("Model:         {}", device.model.as_deref().unwrap_or("N/A"));
    println!("Physical size: {}x{} mm", device.physical_width, device.physical_height);
    println!("Position:      ({}, {})", device.position_x, device.position_y);
    println!("Scale:         {:.2}", device.scale);
    println!("Serial:        {}", device.serial.as_deref().unwrap_or("N/A"));
}

fn main() {
    let name_filter = std::env::args().nth(1);

    let conn = Connection::connect_to_env().expect("failed to connect to Wayland");
    let display = conn.display();
    let mut event_queue = conn.new_event_queue::<AppState>();
    let qh = event_queue.handle();
    let _registry = display.get_registry(&qh, ());

    let mut state = AppState { devices: HashMap::new(), pending: 0, done: 0 };

    event_queue.roundtrip(&mut state).unwrap();

    if state.pending == 0 {
        eprintln!("No kde_output_device_v2 globals found — is this a KDE Plasma Wayland session?");
        std::process::exit(1);
    }

    while state.done < state.pending {
        event_queue.blocking_dispatch(&mut state).unwrap();
    }

    match name_filter {
        Some(name) => {
            let device = state
                .devices
                .values()
                .find(|d| d.name.as_deref() == Some(name.as_str()))
                .unwrap_or_else(|| {
                    eprintln!("Output '{}' not found", name);
                    std::process::exit(1);
                });
            print_device(device);
        }
        None => {
            let mut devices: Vec<&DeviceInfo> = state.devices.values().collect();
            devices.sort_by_key(|d| d.name.as_deref().unwrap_or(""));
            for (i, device) in devices.iter().enumerate() {
                if i > 0 {
                    println!();
                }
                print_device(device);
            }
        }
    }
}
