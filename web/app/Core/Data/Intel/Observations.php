<?php

declare(strict_types=1);

namespace App\Core\Data\Intel;

use App\Core\CoreUnavailable;
use App\Core\Data\Json;

final readonly class Observations
{
    private const KEYS = [
        'bom', 'line_endings', 'final_newline', 'tabs', 'trailing_spaces',
        'invisible', 'invisible_line', 'bidi', 'bidi_line', 'controls', 'controls_line',
    ];

    public function __construct(
        public bool $bom,
        public string $lineEndings,
        public bool $finalNewline,
        public int $tabs,
        public int $trailingSpaces,
        public int $invisible,
        public ?int $invisibleLine,
        public int $bidi,
        public ?int $bidiLine,
        public int $controls,
        public ?int $controlsLine,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data, Stats $stats): self
    {
        Json::exact($data, self::KEYS, 'observations');
        $endings = Json::enum($data, 'line_endings', Vocabulary::LINE_ENDINGS);
        $final = Json::bool($data, 'final_newline');
        if ($endings === 'none' && ($final || $stats->lines > 1)) {
            throw CoreUnavailable::malformed('line_endings');
        }
        [$invisible, $invisibleLine] = self::marks($data, 'invisible', $stats);
        [$bidi, $bidiLine] = self::marks($data, 'bidi', $stats);
        [$controls, $controlsLine] = self::marks($data, 'controls', $stats);

        return new self(
            Json::bool($data, 'bom'),
            $endings,
            $final,
            Json::int($data, 'tabs', 0, $stats->lines),
            Json::int($data, 'trailing_spaces', 0, $stats->lines),
            $invisible,
            $invisibleLine,
            $bidi,
            $bidiLine,
            $controls,
            $controlsLine,
        );
    }

    /**
     * @param  array<array-key, mixed>  $data
     * @return array{0: int, 1: int|null}
     */
    private static function marks(array $data, string $key, Stats $stats): array
    {
        $count = Json::int($data, $key, 0, $stats->chars);
        $line = $data[$key.'_line'] === null ? null : Json::int($data, $key.'_line', 1, $stats->lines);
        if (($count === 0) !== ($line === null)) {
            throw CoreUnavailable::malformed($key.'_line');
        }

        return [$count, $line];
    }
}
