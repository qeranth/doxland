use crate::bytes::{Id, ct_eq, hmac_sha256, is_zero, t_d};
use crate::error::{Error, Result};
use crate::record::{FK_LEN, Record};

pub const COMMITMENT_LEN: usize = 32;
pub const TAG_LEN: usize = 32;
pub const REPORT_ITEMS_MAX: usize = 10;

pub fn commitment(fk: &[u8; FK_LEN], record: &[u8]) -> Result<[u8; COMMITMENT_LEN]> {
    if is_zero(fk) {
        return Err(Error::Frank);
    }
    hmac_sha256(fk, &[&t_d("frank"), record])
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
        Err(Error::Frank)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Delivery {
    pub sender_user: Id,
    pub sender_device: Id,
    pub recipient_user: Id,
    pub recipient_device: Id,
    pub conversation: Id,
    pub seq: u64,
    pub minute: u64,
}

pub fn report_tag(
    k_frank: &[u8; 32],
    c_f: &[u8; COMMITMENT_LEN],
    delivery: &Delivery,
) -> Result<[u8; TAG_LEN]> {
    if !delivery.minute.is_multiple_of(60) || delivery.seq == 0 {
        return Err(Error::Frank);
    }
    hmac_sha256(
        k_frank,
        &[
            &t_d("report-tag"),
            c_f,
            &delivery.sender_user,
            &delivery.sender_device,
            &delivery.recipient_user,
            &delivery.recipient_device,
            &delivery.conversation,
            &delivery.seq.to_be_bytes(),
            &delivery.minute.to_be_bytes(),
        ],
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReportItem<'a> {
    pub record: &'a [u8],
    pub fk: &'a [u8; FK_LEN],
    pub c_f: &'a [u8; COMMITMENT_LEN],
    pub tag: &'a [u8; TAG_LEN],
    pub delivery: Delivery,
}

pub fn verify_report_item(k_frank: &[u8; 32], item: &ReportItem<'_>) -> Result<Record> {
    let commitment_ok = check_commitment(item.fk, item.record, item.c_f).is_ok();
    let expected = report_tag(k_frank, item.c_f, &item.delivery)?;
    let tag_ok = ct_eq(&expected, item.tag);
    if !(commitment_ok && tag_ok) {
        return Err(Error::Frank);
    }
    let record = Record::parse(item.record).map_err(|_| Error::Frank)?;
    if record.from_user == item.delivery.sender_user
        && record.to_user == item.delivery.recipient_user
        && record.from_user != record.to_user
    {
        Ok(record)
    } else {
        Err(Error::Frank)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record::tests::text_record;

    fn delivery() -> Delivery {
        Delivery {
            sender_user: [2; 16],
            sender_device: [12; 16],
            recipient_user: [3; 16],
            recipient_device: [13; 16],
            conversation: [20; 16],
            seq: 7,
            minute: 1_700_000_040,
        }
    }

    #[test]
    fn genuine_reports_verify() {
        let k_frank = [0x33; 32];
        let fk = [0x44; 32];
        let record = text_record("you will regret it")
            .encode()
            .unwrap_or_else(|_| unreachable!());
        let c_f = commitment(&fk, &record).unwrap_or_else(|_| unreachable!());
        let tag = report_tag(&k_frank, &c_f, &delivery()).unwrap_or_else(|_| unreachable!());
        let item = ReportItem {
            record: &record,
            fk: &fk,
            c_f: &c_f,
            tag: &tag,
            delivery: delivery(),
        };
        assert!(verify_report_item(&k_frank, &item).is_ok());
        assert_eq!(
            verify_report_item(&[0x34; 32], &item).err(),
            Some(Error::Frank)
        );
        let altered = text_record("you will regret nothing")
            .encode()
            .unwrap_or_else(|_| unreachable!());
        assert!(
            verify_report_item(
                &k_frank,
                &ReportItem {
                    record: &altered,
                    ..item
                }
            )
            .is_err()
        );
        let other_fk = [0x45; 32];
        assert!(
            verify_report_item(
                &k_frank,
                &ReportItem {
                    fk: &other_fk,
                    ..item
                }
            )
            .is_err()
        );
        for change in 0..7 {
            let mut moved = delivery();
            match change {
                0 => moved.seq += 1,
                1 => moved.minute += 60,
                2 => moved.sender_device = [99; 16],
                3 => moved.recipient_device = [99; 16],
                4 => moved.conversation = [99; 16],
                5 => moved.sender_user = [99; 16],
                _ => moved.recipient_user = [99; 16],
            }
            assert!(
                verify_report_item(
                    &k_frank,
                    &ReportItem {
                        delivery: moved,
                        ..item
                    }
                )
                .is_err(),
                "{change}"
            );
        }
        let mut swapped = delivery();
        core::mem::swap(&mut swapped.sender_user, &mut swapped.recipient_user);
        let swapped_tag = report_tag(&k_frank, &c_f, &swapped).unwrap_or_else(|_| unreachable!());
        assert!(
            verify_report_item(
                &k_frank,
                &ReportItem {
                    tag: &swapped_tag,
                    delivery: swapped,
                    ..item
                }
            )
            .is_err()
        );
    }

    #[test]
    fn tags_need_whole_minutes_and_a_sequence() {
        let c_f = [1u8; 32];
        let mut odd = delivery();
        odd.minute += 1;
        assert_eq!(report_tag(&[1; 32], &c_f, &odd), Err(Error::Frank));
        let mut zero = delivery();
        zero.seq = 0;
        assert_eq!(report_tag(&[1; 32], &c_f, &zero), Err(Error::Frank));
        assert_eq!(commitment(&[0; 32], b"x"), Err(Error::Frank));
    }
}
