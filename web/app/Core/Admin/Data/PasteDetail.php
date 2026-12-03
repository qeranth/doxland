<?php

declare(strict_types=1);

namespace App\Core\Admin\Data;

use App\Core\CoreUnavailable;
use App\Core\Data\Appeal;
use App\Core\Data\Json;
use App\Core\Data\Note;
use App\Core\Data\PasteMeta;
use App\Core\Data\Revision;

final readonly class PasteDetail
{
    /**
     * @param  list<Report>  $reports
     * @param  list<Flag>  $flags
     * @param  list<Revision>  $revisions
     * @param  list<Note>  $notes
     */
    public function __construct(
        public PasteMeta $paste,
        public ?Preview $preview,
        public array $reports,
        public array $flags,
        public array $revisions = [],
        public array $notes = [],
        public ?Appeal $appeal = null,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        $preview = $data['preview'] ?? null;
        $paste = PasteMeta::fromArray(Json::object($data, 'paste'));
        $appeal = $data['appeal'] ?? null;
        $notes = array_key_exists('notes', $data) ? Note::listFrom(Json::list($data, 'notes')) : [];
        if (count($notes) > 50) {
            throw CoreUnavailable::malformed('notes');
        }

        return new self(
            $paste,
            $preview === null ? null : Preview::fromArray(Json::asObject($preview, 'preview')),
            Report::listFrom(Json::list($data, 'reports')),
            Flag::listFrom(Json::list($data, 'flags')),
            array_key_exists('revisions', $data) ? Revision::listFrom(Json::list($data, 'revisions'), $paste->id) : [],
            $notes,
            $appeal === null ? null : Appeal::fromArray(Json::asObject($appeal, 'appeal'), true),
        );
    }
}
