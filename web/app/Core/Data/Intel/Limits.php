<?php

declare(strict_types=1);

namespace App\Core\Data\Intel;

final class Limits
{
    public const SCHEMA = 1;

    public const ENGINE_MAX = 65_535;

    public const PERCENT_MAX = 100;

    public const LANG_SURE = 50;

    public const CONTENT_BYTES_MAX = 2_097_152;

    public const SHOWN_LINES_MAX = 10_000;

    public const SHOWN_BYTES_MAX = 1_048_576;

    public const BLOCKS_MAX = 2_000;

    public const SPANS_MAX = 100_000;

    public const LINE_SPANS_MAX = 256;

    public const LINKS_MAX = 5_000;

    public const LINE_LINKS_MAX = 64;

    public const URL_BYTES_MAX = 2_048;

    public const OUTLINE_MAX = 200;

    public const OUTLINE_NAME_CHARS_MAX = 64;

    public const FENCE_CHARS_MAX = 32;

    public const PREVIEW_ROWS_MAX = 50;

    public const PREVIEW_COLUMNS_MAX = 20;

    public const PREVIEW_CELL_CHARS_MAX = 200;

    public const TABLE_COLUMNS_MAX = 1_000;

    public const LIST_ITEMS_MAX = 1_000;

    public const LIST_DEPTH_MAX = 3;

    public const LIST_START_MAX = 999_999_999;

    public const QUOTE_DEPTH_MAX = 3;

    public const HEADING_LEVEL_MAX = 6;

    public const WORDS_PER_MINUTE = 230;

    public const CJK_PER_MINUTE = 500;
}
