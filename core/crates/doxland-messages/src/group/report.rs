use crate::bytes::{Id, ct_eq, hmac_sha256, is_zero, t_g};
use crate::error::{Error, Result};
use crate::frank::{COMMITMENT_LEN, TAG_LEN};
use crate::group::Family;
use crate::group::message::GroupRecord;
use crate::record::FK_LEN;

pub fn commitment(fk: &[u8; FK_LEN], record: &[u8]) -> Result<[u8; COMMITMENT_LEN]> {
    if is_zero(fk) {
        return Err(Error::GroupFrank);
    }
    hmac_sha256(fk, &[&t_g("frank"), record]).map_err(|_| Error::GroupFrank)
}

pub fn check_commitment(
    fk: &[u8; FK_LEN],
    record: &[u8],
    c_f: &[u8; COMMITMENT_LEN],
) -> Result<()> {
    let computed = commitment(fk, record)?;
    if ct_eq(&computed, c_f) {
        Ok(())
    } else {
        Err(Error::GroupFrank)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct GroupDelivery {
    pub sender_user: Id,
    pub sender_device: Id,
    pub group: Id,
    pub family: Family,
    pub epoch: u32,
    pub seq: u64,
    pub minute: u64,
}

pub fn report_tag(
    k_frank: &[u8; 32],
    c_f: &[u8; COMMITMENT_LEN],
    delivery: &GroupDelivery,
) -> Result<[u8; TAG_LEN]> {
    if !delivery.minute.is_multiple_of(60)
        || delivery.seq == 0
        || delivery.epoch == 0
        || is_zero(k_frank)
        || is_zero(&delivery.sender_user)
        || is_zero(&delivery.sender_device)
        || is_zero(&delivery.group)
    {
        return Err(Error::GroupFrank);
    }
    hmac_sha256(
        k_frank,
        &[
            &t_g("report-tag"),
            c_f,
            &delivery.sender_user,
            &delivery.sender_device,
            &delivery.group,
            &[delivery.family.byte()],
            &delivery.epoch.to_be_bytes(),
            &delivery.seq.to_be_bytes(),
            &delivery.minute.to_be_bytes(),
        ],
    )
    .map_err(|_| Error::GroupFrank)
}

pub fn check_report_record(
    record: &[u8],
    fk: &[u8; FK_LEN],
    c_f: &[u8; COMMITMENT_LEN],
) -> Result<GroupRecord> {
    check_commitment(fk, record, c_f)?;
    GroupRecord::parse(record).map_err(|_| Error::GroupFrank)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GroupReportItem<'a> {
    pub record: &'a [u8],
    pub fk: &'a [u8; FK_LEN],
    pub c_f: &'a [u8; COMMITMENT_LEN],
    pub tag: &'a [u8; TAG_LEN],
    pub delivery: GroupDelivery,
}

pub fn verify_report_item(k_frank: &[u8; 32], item: &GroupReportItem<'_>) -> Result<GroupRecord> {
    let commitment_ok = check_commitment(item.fk, item.record, item.c_f).is_ok();
    let expected = report_tag(k_frank, item.c_f, &item.delivery)?;
    let tag_ok = ct_eq(&expected, item.tag);
    if !(commitment_ok && tag_ok) {
        return Err(Error::GroupFrank);
    }
    let record = GroupRecord::parse(item.record).map_err(|_| Error::GroupFrank)?;
    if record.from_user == item.delivery.sender_user
        && record.group == item.delivery.group
        && record.epoch == item.delivery.epoch
    {
        Ok(record)
    } else {
        Err(Error::GroupFrank)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::group::message::tests::text_record;
    use crate::group::tests::GROUP;

    fn delivery() -> GroupDelivery {
        GroupDelivery {
            sender_user: [0x12; 16],
            sender_device: [0x13; 16],
            group: GROUP,
            family: Family::Group,
            epoch: 2,
            seq: 41,
            minute: 1_800_000_060,
        }
    }

    #[test]
    fn genuine_group_reports_verify_and_every_change_fails() {
        let k_frank = [0x33; 32];
        let fk = [0x44; 32];
        let record = text_record("meet at the pier")
            .encode()
            .unwrap_or_else(|_| unreachable!());
        let c_f = commitment(&fk, &record).unwrap_or_else(|_| unreachable!());
        assert_ne!(
            Some(c_f),
            crate::frank::commitment(&fk, &record).ok(),
            "group and direct commitments use distinct labels"
        );
        let tag = report_tag(&k_frank, &c_f, &delivery()).unwrap_or_else(|_| unreachable!());
        let item = GroupReportItem {
            record: &record,
            fk: &fk,
            c_f: &c_f,
            tag: &tag,
            delivery: delivery(),
        };
        assert!(verify_report_item(&k_frank, &item).is_ok());
        assert!(check_report_record(&record, &fk, &c_f).is_ok());
        assert_eq!(
            verify_report_item(&[0x34; 32], &item).err(),
            Some(Error::GroupFrank)
        );
        let other_fk = [0x45; 32];
        assert_eq!(
            verify_report_item(
                &k_frank,
                &GroupReportItem {
                    fk: &other_fk,
                    ..item
                }
            )
            .err(),
            Some(Error::GroupFrank)
        );
        let altered = text_record("meet at the station")
            .encode()
            .unwrap_or_else(|_| unreachable!());
        assert_eq!(
            verify_report_item(
                &k_frank,
                &GroupReportItem {
                    record: &altered,
                    ..item
                }
            )
            .err(),
            Some(Error::GroupFrank)
        );
        for change in 0..7 {
            let mut moved = delivery();
            match change {
                0 => moved.seq += 1,
                1 => moved.minute += 60,
                2 => moved.sender_device = [0x99; 16],
                3 => moved.group = [0x99; 16],
                4 => moved.family = Family::Crew,
                5 => moved.epoch = 3,
                _ => moved.sender_user = [0x99; 16],
            }
            assert_eq!(
                verify_report_item(
                    &k_frank,
                    &GroupReportItem {
                        delivery: moved,
                        ..item
                    }
                )
                .err(),
                Some(Error::GroupFrank),
                "{change}"
            );
            let retagged = report_tag(&k_frank, &c_f, &moved).unwrap_or_else(|_| unreachable!());
            let consistent = GroupReportItem {
                tag: &retagged,
                delivery: moved,
                ..item
            };
            let expected_ok = matches!(change, 0 | 1 | 2 | 4);
            assert_eq!(
                verify_report_item(&k_frank, &consistent).is_ok(),
                expected_ok,
                "{change}"
            );
        }
    }

    #[test]
    fn tags_need_whole_minutes_a_sequence_and_an_epoch() {
        let c_f = [1u8; 32];
        let mut odd = delivery();
        odd.minute += 1;
        assert_eq!(report_tag(&[1; 32], &c_f, &odd), Err(Error::GroupFrank));
        let mut zero = delivery();
        zero.seq = 0;
        assert_eq!(report_tag(&[1; 32], &c_f, &zero), Err(Error::GroupFrank));
        let mut no_epoch = delivery();
        no_epoch.epoch = 0;
        assert_eq!(
            report_tag(&[1; 32], &c_f, &no_epoch),
            Err(Error::GroupFrank)
        );
        assert_eq!(
            report_tag(&[0; 32], &c_f, &delivery()),
            Err(Error::GroupFrank)
        );
        assert_eq!(commitment(&[0; 32], b"x"), Err(Error::GroupFrank));
        assert_eq!(
            check_commitment(&[1; 32], b"x", &[0; 32]),
            Err(Error::GroupFrank)
        );
    }
}
