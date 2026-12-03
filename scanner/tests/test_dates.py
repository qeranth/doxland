import datetime

import pytest

from doxland_scanner.detectors import dates
from doxland_scanner.text import fold_lexical

TODAY = datetime.date(2026, 10, 31)


def _found(raw: str) -> bool:
    text = fold_lexical(raw)
    return dates.contains_birth_date(text, 0, len(text), TODAY)


@pytest.mark.parametrize(
    "raw",
    [
        "12.03.1990",
        "1990-03-12",
        "03/12/1990",
        "12-03-90",
        "1990/3/12",
        "19900312",
        "1990年3月12日",
        "1990년 3월 12일",
        "平成2年3月12日",
        "昭和64年1月7日",
        "令和元年5月1日",
        "12 March 1990",
        "March 12, 1990",
        "12th of March 1990",
        "12. März 1990",
        "12 mars 1990",
        "12 de marzo de 1990",
        "12 de março de 1990",
        "12 marzo 1990",
        "12 maart 1990",
        "12 marca 1990",
        "12. března 1990",
        "12 martie 1990",
        "12 марта 1990",
        "12 березня 1990",
        "12 Mart 1990",
        "12 Maret 1990",
        "12 Mac 1990",
        "Marso 12, 1990",
        "12 Machi 1990",
        "12 مارس 1990",
        "١٢ مارس ١٩٩٠",
        "۱۲ فروردین ۱۳۶۹",
        "۱۳۶۹/۰۵/۱۲",
        "1410/05/12",
        "12 मार्च 1990",
        "১২ মার্চ ১৯৯০",
        "12 มีนาคม 2533",
        "12/03/2533",
        "ngày 12 tháng 3 năm 1990",
        "Jakarta, 12 Maret 1990",
    ],
)
def test_birth_dates_in_many_scripts(raw: str) -> None:
    assert _found(raw), raw


@pytest.mark.parametrize(
    "raw",
    [
        "31.02.1990",
        "13.13.1990",
        "12.03.2030",
        "12.03.1850",
        "1990-03",
        "1.2.3",
        "12 Frobruary 1990",
        "12 مارس 2099",
        "۴۰ فروردین ۱۳۶۹",
        "1990年13月1日",
        "平成40年3月12日",
        "on time",
        "",
    ],
)
def test_impossible_or_absent_dates(raw: str) -> None:
    assert not _found(raw), raw


def test_window_bounds_are_respected() -> None:
    text = "born: soon; joined 12.03.1990"
    assert not dates.contains_birth_date(text, 0, 10, TODAY)
    assert dates.contains_birth_date(text, 0, len(text), TODAY)


def test_plausibility_limits() -> None:
    assert dates.plausible_birth(1906, 10, 31, TODAY)
    assert not dates.plausible_birth(1905, 1, 1, TODAY)
    assert not dates.plausible_birth(2026, 11, 1, TODAY)
    assert dates.plausible_birth(2026, 10, 31, TODAY)
    assert not dates.plausible_birth(1990, 2, 30, TODAY)


def test_month_table_has_every_language() -> None:
    assert dates.MONTH_NAMES["marz"] == (3, dates.Calendar.GREGORIAN)
    assert dates.MONTH_NAMES[fold_lexical("فروردین")] == (1, dates.Calendar.SOLAR_HIJRI)
    assert dates.MONTH_NAMES[fold_lexical("Aralık")][0] == 12
    assert dates.MONTH_NAMES[fold_lexical("грудня")][0] == 12
