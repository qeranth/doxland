<?php

declare(strict_types=1);

namespace App\Core\Data\Intel;

use App\Core\CoreUnavailable;
use App\Core\Data\Json;

final readonly class DataBlock implements Block
{
    /**
     * @param  'json'|'yaml'|'xml'|'csv'|'tsv'  $format
     * @param  list<list<list<string>>>  $lines
     */
    public function __construct(
        private int $from,
        private int $to,
        public string $format,
        public bool $valid,
        public ?DataError $error,
        public bool $highlighted,
        public array $lines,
        public ?DataTable $table,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data, Scope $scope): self
    {
        Json::exact($data, ['type', 'from', 'to', 'format', 'valid', 'error', 'highlighted', 'lines', 'table'], 'data');
        [$from, $to] = $scope->range($data);
        $format = Json::enum($data, 'format', Vocabulary::FORMATS);
        $valid = Json::bool($data, 'valid');
        if (($data['error'] === null) !== $valid) {
            throw CoreUnavailable::malformed('error');
        }
        $error = $data['error'] === null ? null : DataError::fromArray(Json::asObject($data['error'], 'error'), $format, $scope->contentLines);
        $highlighted = Json::bool($data, 'highlighted');
        if ($format === 'csv' || $format === 'tsv') {
            if ($highlighted || Json::list($data, 'lines') !== []) {
                throw CoreUnavailable::malformed('lines');
            }
            $table = DataTable::fromArray(Json::object($data, 'table'), $format, $to - $from + 1);

            return new self($from, $to, $format, $valid, $error, false, [], $table);
        }
        if ($data['table'] !== null) {
            throw CoreUnavailable::malformed('table');
        }

        return new self($from, $to, $format, $valid, $error, $highlighted, Spans::lines($data, 'lines', Spans::CODE, false, $scope, $to - $from + 1), null);
    }

    public function from(): int
    {
        return $this->from;
    }

    public function to(): int
    {
        return $this->to;
    }
}
