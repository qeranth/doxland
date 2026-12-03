<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;
use Carbon\CarbonImmutable;

final readonly class Peek
{
    public const HEAD_LINES = 6;

    public const HEAD_CHARS = 80;

    /**
     * @param  'rich'|'elite'|null  $rank
     * @param  list<string>  $head
     */
    public function __construct(
        public string $id,
        public string $title,
        public ?string $author,
        public ?string $rank,
        public CarbonImmutable $createdAt,
        public int $lines,
        public array $head,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        $author = Json::nullableString($data, 'author', Json::USERNAME);
        $rank = Rank::optional($data, 'rank');
        if ($author === null && $rank !== null) {
            throw CoreUnavailable::malformed('rank');
        }

        return new self(
            Json::string($data, 'id', Json::PASTE_ID),
            Json::string($data, 'title', null, 120),
            $author,
            $rank,
            Json::time($data, 'created_at'),
            Json::int($data, 'lines'),
            self::lines(Json::list($data, 'head'), self::HEAD_LINES, self::HEAD_CHARS),
        );
    }

    /**
     * @param  list<mixed>  $values
     * @return list<string>
     */
    public static function lines(array $values, int $maxLines, int $maxChars): array
    {
        if (count($values) > $maxLines) {
            throw CoreUnavailable::malformed('head');
        }
        $out = [];
        foreach ($values as $line) {
            if (! is_string($line) || ! mb_check_encoding($line, 'UTF-8') || mb_strlen($line) > $maxChars || str_contains($line, "\n")) {
                throw CoreUnavailable::malformed('head');
            }
            $out[] = $line;
        }

        return $out;
    }

    /** @return array{id: string, title: string, author: string|null, rank: string|null, at: string, lines: int, head: list<string>} */
    public function toJson(): array
    {
        return [
            'id' => $this->id,
            'title' => $this->title,
            'author' => $this->author,
            'rank' => $this->rank,
            'at' => $this->createdAt->utc()->format('Y-m-d\TH:i:s\Z'),
            'lines' => $this->lines,
            'head' => $this->head,
        ];
    }
}
