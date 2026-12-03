<?php

declare(strict_types=1);

namespace App\Core\Admin\Data;

use App\Core\CoreUnavailable;
use App\Core\Data\Appeal;
use App\Core\Data\Json;
use App\Core\Data\PasteMeta;

final readonly class AppealDetail
{
    /**
     * @param  list<Report>  $reports
     * @param  list<Flag>  $flags
     */
    public function __construct(
        public Appeal $appeal,
        public ?PasteMeta $paste,
        public array $reports,
        public array $flags,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        $appeal = Appeal::fromArray(Json::object($data, 'appeal'), true);
        if (! array_key_exists('paste', $data)) {
            throw CoreUnavailable::malformed('paste');
        }
        $paste = $data['paste'] === null ? null : PasteMeta::fromArray(Json::object($data, 'paste'));
        if ($paste !== null && $paste->id !== $appeal->pasteId) {
            throw CoreUnavailable::malformed('paste');
        }

        return new self(
            $appeal,
            $paste,
            Report::listFrom(Json::list($data, 'reports')),
            Flag::listFrom(Json::list($data, 'flags')),
        );
    }
}
