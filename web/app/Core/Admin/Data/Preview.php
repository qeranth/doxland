<?php

declare(strict_types=1);

namespace App\Core\Admin\Data;

use App\Core\Data\Json;
use App\Core\Data\ViewContent;

final readonly class Preview
{
    public const LINES = 200;

    public function __construct(
        public ?ViewContent $content,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        $mode = Json::enum($data, 'mode', ['plain', 'encrypted']);

        return new self($mode === 'encrypted' ? null : ViewContent::plain($data, self::LINES));
    }

    public function isEncrypted(): bool
    {
        return $this->content === null;
    }
}
