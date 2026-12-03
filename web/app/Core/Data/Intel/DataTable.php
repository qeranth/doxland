<?php

declare(strict_types=1);

namespace App\Core\Data\Intel;

use App\Core\CoreUnavailable;
use App\Core\Data\Json;

final readonly class DataTable
{
    /**
     * @param  list<string>|null  $head
     * @param  list<list<string>>  $body
     */
    public function __construct(
        public string $delimiter,
        public bool $header,
        public int $columns,
        public int $rows,
        public ?array $head,
        public array $body,
        public bool $truncated,
    ) {}

    /**
     * @param  array<array-key, mixed>  $data
     * @param  'csv'|'tsv'  $format
     */
    public static function fromArray(array $data, string $format, int $lines): self
    {
        Json::exact($data, ['delimiter', 'header', 'columns', 'rows', 'head', 'body', 'truncated'], 'table');
        $delimiter = Json::enum($data, 'delimiter', Vocabulary::DELIMITERS);
        if (($delimiter === "\t") !== ($format === 'tsv')) {
            throw CoreUnavailable::malformed('delimiter');
        }
        $header = Json::bool($data, 'header');
        $columns = Json::int($data, 'columns', 1, Limits::TABLE_COLUMNS_MAX);
        $rows = Json::int($data, 'rows', 0, $lines);
        $kept = min($columns, Limits::PREVIEW_COLUMNS_MAX);
        if (($data['head'] === null) === $header) {
            throw CoreUnavailable::malformed('head');
        }
        $head = $data['head'] === null ? null : self::row($data['head'], $kept, $kept);
        $items = Json::list($data, 'body');
        if (count($items) > min($rows, Limits::PREVIEW_ROWS_MAX)) {
            throw CoreUnavailable::malformed('body');
        }
        $body = [];
        foreach ($items as $item) {
            $body[] = self::row($item, 0, Limits::PREVIEW_COLUMNS_MAX);
        }

        return new self($delimiter, $header, $columns, $rows, $head, $body, Json::bool($data, 'truncated'));
    }

    /** @return list<string> */
    private static function row(mixed $cells, int $min, int $max): array
    {
        if (! is_array($cells) || ! array_is_list($cells) || count($cells) < $min || count($cells) > $max) {
            throw CoreUnavailable::malformed('cells');
        }
        $row = [];
        foreach ($cells as $cell) {
            if (! is_string($cell) || mb_strlen($cell) > Limits::PREVIEW_CELL_CHARS_MAX + 1 || preg_match('/[\r\n]/', $cell) === 1) {
                throw CoreUnavailable::malformed('cells');
            }
            $row[] = $cell;
        }

        return $row;
    }
}
