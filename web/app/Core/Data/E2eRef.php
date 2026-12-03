<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;

final readonly class E2eRef
{
    public const MODES = ['key', 'key_passphrase', 'passphrase'];

    public const ENVELOPE_ID = '/\A[A-Za-z0-9_-]{42}[AEIMQUYcgkosw048]\z/';

    /** @param 'key'|'key_passphrase'|'passphrase' $mode */
    public function __construct(
        public int $v,
        public string $id,
        public string $mode,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        if (count($data) !== 3) {
            throw CoreUnavailable::malformed('e2e');
        }

        return new self(
            Json::int($data, 'v', 2, 2),
            Json::string($data, 'id', self::ENVELOPE_ID, 43),
            Json::enum($data, 'mode', self::MODES),
        );
    }
}
