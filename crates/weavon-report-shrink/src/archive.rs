use crate::{Codec, Result, with_session};
use alloc::vec::Vec;
use weavon_base::Fuel;
use weavon_opc_kernel::zip;

pub(crate) fn write(
    name: &str,
    case: &[u8],
    manifest: &[u8],
    fuel: &mut Fuel,
    codec: &mut dyn Codec,
) -> Result<Vec<u8>> {
    with_session(fuel, codec, |session| {
        zip::write([(name, case), ("report.json", manifest)], session)
    })
}
