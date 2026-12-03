<?php

declare(strict_types=1);

namespace App\Core\Data\Intel;

use App\Core\Data\Json;

final readonly class DataError
{
    public function __construct(
        public int $line,
        public int $column,
        public string $code,
    ) {}

    /**
     * @param  array<array-key, mixed>  $data
     * @param  'json'|'yaml'|'xml'|'csv'|'tsv'  $format
     */
    public static function fromArray(array $data, string $format, int $lines): self
    {
        Json::exact($data, ['line', 'column', 'code'], 'error');

        return new self(
            Json::int($data, 'line', 1, max(1, $lines)),
            Json::int($data, 'column', 1, Limits::CONTENT_BYTES_MAX),
            Json::enum($data, 'code', Vocabulary::ERRORS[$format]),
        );
    }
}
