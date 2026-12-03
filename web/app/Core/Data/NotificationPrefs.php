<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;

final readonly class NotificationPrefs
{
    /**
     * @param  list<value-of<SocialCodes::SWITCHABLE_TYPES>>  $site
     * @param  list<value-of<SocialCodes::SWITCHABLE_TYPES>>  $telegram
     */
    public function __construct(
        public array $site,
        public array $telegram,
        public bool $telegramLinked,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        return new self(
            self::types($data, 'site'),
            self::types($data, 'telegram'),
            Json::bool($data, 'telegram_linked'),
        );
    }

    /**
     * @param  array<array-key, mixed>  $data
     * @return list<value-of<SocialCodes::SWITCHABLE_TYPES>>
     */
    private static function types(array $data, string $key): array
    {
        $values = Json::list($data, $key);
        $known = [];
        foreach (SocialCodes::SWITCHABLE_TYPES as $type) {
            if (in_array($type, $values, true)) {
                $known[] = $type;
            }
        }
        if (count($known) !== count($values)) {
            throw CoreUnavailable::malformed($key);
        }

        return $known;
    }

    public function on(string $channel, string $type): bool
    {
        return in_array($type, $channel === 'telegram' ? $this->telegram : $this->site, true);
    }
}
