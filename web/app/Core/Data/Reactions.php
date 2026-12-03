<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;

final readonly class Reactions
{
    /**
     * @param  array<value-of<SocialCodes::REACTIONS>, int>  $counts
     * @param  list<value-of<SocialCodes::REACTIONS>>  $mine
     */
    public function __construct(
        public array $counts,
        public array $mine,
    ) {}

    public static function none(): self
    {
        return new self([], []);
    }

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        Json::exact($data, ['counts', 'mine'], 'reactions');
        $counts = self::counts($data['counts'], 'counts');
        $mine = SocialCodes::reactionList($data, 'mine');
        foreach ($mine as $code) {
            if (($counts[$code] ?? 0) < 1) {
                throw CoreUnavailable::malformed('mine');
            }
        }

        return new self($counts, $mine);
    }

    /** @return array<value-of<SocialCodes::REACTIONS>, int> */
    public static function counts(mixed $value, string $what): array
    {
        if (! is_array($value) || ($value !== [] && array_is_list($value)) || count($value) > count(SocialCodes::REACTIONS)) {
            throw CoreUnavailable::malformed($what);
        }
        $out = [];
        foreach (SocialCodes::REACTIONS as $code) {
            if (! array_key_exists($code, $value)) {
                continue;
            }
            $count = $value[$code];
            if (! is_int($count) || $count < 0 || $count > SocialCodes::MAX_COUNT) {
                throw CoreUnavailable::malformed($what);
            }
            if ($count > 0) {
                $out[$code] = $count;
            }
        }
        foreach (array_keys($value) as $key) {
            if (! in_array($key, SocialCodes::REACTIONS, true)) {
                throw CoreUnavailable::malformed($what);
            }
        }

        return $out;
    }

    public function total(): int
    {
        return array_sum($this->counts);
    }

    /** @return array{counts: array<string, int>, mine: list<string>} */
    public function toJson(): array
    {
        return ['counts' => $this->counts, 'mine' => $this->mine];
    }
}
