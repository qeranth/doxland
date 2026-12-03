use crate::bytes::{ID_LEN, Id, KEY_LEN, Reader, SIGNATURE_LEN, is_zero, t_d};
use crate::error::{Error, Result};
use crate::identity::{IdentitySecrets, verify, verifying_key};

pub const ROSTER_MAGIC: [u8; 4] = *b"DXRL";
pub const ROSTER_VERSION: u8 = 0x01;
pub const DEVICES_MAX: usize = 5;
pub const ROSTER_HEADER_LEN: usize = 4 + 1 + ID_LEN + 4 + 8 + 1;
pub const DEVICE_ENTRY_LEN: usize = ID_LEN + 2 * KEY_LEN + 4;
pub const ROSTER_MIN_LEN: usize = ROSTER_HEADER_LEN + DEVICE_ENTRY_LEN + SIGNATURE_LEN;
pub const ROSTER_MAX_LEN: usize =
    ROSTER_HEADER_LEN + DEVICES_MAX * DEVICE_ENTRY_LEN + SIGNATURE_LEN;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Device {
    pub id: Id,
    pub ik: [u8; KEY_LEN],
    pub sk: [u8; KEY_LEN],
    pub added_day: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Roster {
    pub user: Id,
    pub aik_version: u32,
    pub version: u64,
    pub devices: Vec<Device>,
}

impl Roster {
    pub fn device(&self, id: &Id) -> Option<&Device> {
        self.devices.iter().find(|device| device.id == *id)
    }

    fn check(&self) -> Result<()> {
        let count_ok = (1..=DEVICES_MAX).contains(&self.devices.len());
        let ordered = self.devices.windows(2).all(|pair| pair[0].id < pair[1].id);
        let fields_ok = self.devices.iter().all(|device| {
            !is_zero(&device.id)
                && !is_zero(&device.ik)
                && verifying_key(&device.sk, Error::Roster).is_ok()
        });
        if count_ok
            && ordered
            && fields_ok
            && !is_zero(&self.user)
            && self.aik_version >= 1
            && self.version >= 1
        {
            Ok(())
        } else {
            Err(Error::Roster)
        }
    }

    pub fn body(&self) -> Result<Vec<u8>> {
        self.check()?;
        let count = u8::try_from(self.devices.len()).map_err(|_| Error::Roster)?;
        let mut out = Vec::with_capacity(ROSTER_HEADER_LEN + self.devices.len() * DEVICE_ENTRY_LEN);
        out.extend_from_slice(&ROSTER_MAGIC);
        out.push(ROSTER_VERSION);
        out.extend_from_slice(&self.user);
        out.extend_from_slice(&self.aik_version.to_be_bytes());
        out.extend_from_slice(&self.version.to_be_bytes());
        out.push(count);
        for device in &self.devices {
            out.extend_from_slice(&device.id);
            out.extend_from_slice(&device.ik);
            out.extend_from_slice(&device.sk);
            out.extend_from_slice(&device.added_day.to_be_bytes());
        }
        Ok(out)
    }

    pub fn sign(&self, secrets: &IdentitySecrets) -> Result<Vec<u8>> {
        let mut out = self.body()?;
        let signature = secrets.sign(&t_d("roster"), &out);
        out.extend_from_slice(&signature);
        Ok(out)
    }
}

pub fn parse_roster_body(bytes: &[u8]) -> Result<Roster> {
    if !(ROSTER_MIN_LEN - SIGNATURE_LEN..=ROSTER_MAX_LEN - SIGNATURE_LEN).contains(&bytes.len()) {
        return Err(Error::Roster);
    }
    let mut reader = Reader::new(bytes, Error::Roster);
    reader.magic(ROSTER_MAGIC, ROSTER_VERSION)?;
    let user = reader.array()?;
    let aik_version = reader.u32()?;
    let version = reader.u64()?;
    let count = usize::from(reader.u8()?);
    if !(1..=DEVICES_MAX).contains(&count)
        || bytes.len() != ROSTER_HEADER_LEN + count * DEVICE_ENTRY_LEN
    {
        return Err(Error::Roster);
    }
    let mut devices = Vec::with_capacity(count);
    for _ in 0..count {
        devices.push(Device {
            id: reader.array()?,
            ik: reader.array()?,
            sk: reader.array()?,
            added_day: reader.u32()?,
        });
    }
    reader.finish()?;
    let roster = Roster {
        user,
        aik_version,
        version,
        devices,
    };
    roster.check()?;
    Ok(roster)
}

pub fn parse_roster(bytes: &[u8]) -> Result<(Roster, [u8; SIGNATURE_LEN])> {
    if !(ROSTER_MIN_LEN..=ROSTER_MAX_LEN).contains(&bytes.len()) {
        return Err(Error::Roster);
    }
    let (body, signature) = bytes.split_at(bytes.len() - SIGNATURE_LEN);
    let roster = parse_roster_body(body)?;
    let signature = signature.try_into().map_err(|_| Error::Roster)?;
    Ok((roster, signature))
}

pub fn verify_roster(
    bytes: &[u8],
    aik: &[u8; KEY_LEN],
    user: &Id,
    aik_version: u32,
    min_version: u64,
) -> Result<Roster> {
    let (roster, signature) = parse_roster(bytes)?;
    if roster.user != *user || roster.aik_version != aik_version || roster.version < min_version {
        return Err(Error::Roster);
    }
    verify(
        aik,
        &t_d("roster"),
        &bytes[..bytes.len() - SIGNATURE_LEN],
        &signature,
        Error::Roster,
    )?;
    Ok(roster)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secrets() -> IdentitySecrets {
        IdentitySecrets::new([3; 32], [4; 32]).unwrap_or_else(|_| unreachable!())
    }

    fn device(id: u8) -> Device {
        let signing = IdentitySecrets::new([id; 32], [id; 32]).unwrap_or_else(|_| unreachable!());
        Device {
            id: [id; 16],
            ik: [id ^ 0x11; 32],
            sk: signing.aik(),
            added_day: 20_400 + u32::from(id),
        }
    }

    fn roster(devices: Vec<Device>) -> Roster {
        Roster {
            user: [1; 16],
            aik_version: 2,
            version: 5,
            devices,
        }
    }

    #[test]
    fn signed_rosters_verify_with_their_bounds() {
        let secrets = secrets();
        for count in 1..=DEVICES_MAX {
            let devices: Vec<Device> = (1..=u8::try_from(count).unwrap_or(1)).map(device).collect();
            let signed = roster(devices.clone())
                .sign(&secrets)
                .unwrap_or_else(|_| unreachable!());
            assert_eq!(
                signed.len(),
                ROSTER_HEADER_LEN + count * DEVICE_ENTRY_LEN + 64
            );
            let verified = verify_roster(&signed, &secrets.aik(), &[1; 16], 2, 5)
                .unwrap_or_else(|_| unreachable!());
            assert_eq!(verified.devices, devices);
            assert_eq!(
                verify_roster(&signed, &secrets.aik(), &[1; 16], 2, 6),
                Err(Error::Roster)
            );
            assert_eq!(
                verify_roster(&signed, &secrets.aik(), &[1; 16], 3, 5),
                Err(Error::Roster)
            );
            assert_eq!(
                verify_roster(&signed, &secrets.aik(), &[2; 16], 2, 5),
                Err(Error::Roster)
            );
            let other = IdentitySecrets::new([5; 32], [6; 32]).unwrap_or_else(|_| unreachable!());
            assert_eq!(
                verify_roster(&signed, &other.aik(), &[1; 16], 2, 5),
                Err(Error::Roster)
            );
        }
    }

    #[test]
    fn malformed_rosters_are_refused() {
        let secrets = secrets();
        assert_eq!(roster(vec![]).sign(&secrets), Err(Error::Roster));
        assert_eq!(
            roster((1..=6).map(device).collect()).sign(&secrets),
            Err(Error::Roster)
        );
        assert_eq!(
            roster(vec![device(2), device(1)]).sign(&secrets),
            Err(Error::Roster)
        );
        assert_eq!(
            roster(vec![device(1), device(1)]).sign(&secrets),
            Err(Error::Roster)
        );
        let mut zero = device(1);
        zero.ik = [0; 32];
        assert_eq!(roster(vec![zero]).sign(&secrets), Err(Error::Roster));
        let signed = roster(vec![device(1), device(2)])
            .sign(&secrets)
            .unwrap_or_else(|_| unreachable!());
        for index in 0..signed.len() {
            let mut bad = signed.clone();
            bad[index] ^= 1;
            assert!(
                verify_roster(&bad, &secrets.aik(), &[1; 16], 2, 1).is_err(),
                "{index}"
            );
        }
        assert!(
            verify_roster(&signed[..signed.len() - 1], &secrets.aik(), &[1; 16], 2, 1).is_err()
        );
        let mut longer = signed.clone();
        longer.push(0);
        assert!(verify_roster(&longer, &secrets.aik(), &[1; 16], 2, 1).is_err());
    }
}
