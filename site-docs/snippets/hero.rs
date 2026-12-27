use nsh_connectivity::{Connectivity, ConnectivityError, Reachability};

pub async fn is_online() -> Result<bool, ConnectivityError> {
    let state = Connectivity::new().refresh().await?;
    Ok(state.is_internet_reachable == Reachability::Reachable)
}
