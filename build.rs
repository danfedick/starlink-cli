fn main() -> Result<(), Box<dyn std::error::Error>> {
    tonic_build::configure()
        .build_server(false)
        .compile_protos(
            &["proto/spacex/api/device/device.proto"],
            &["proto"],
        )?;
    Ok(())
}
