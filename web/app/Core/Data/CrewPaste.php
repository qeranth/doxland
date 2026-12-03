<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;

final readonly class CrewPaste
{
    /** @param 'public'|'members' $mode */
    public function __construct(
        public PasteMeta $paste,
        public string $mode,
        public ?int $epoch,
        public ?string $entry,
        public ?string $root = null,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data, bool $member): self
    {
        Json::exact($data, ['paste', 'mode', 'epoch', 'entry', 'root'], 'crew_paste');
        $paste = PasteMeta::fromArray(Json::object($data, 'paste'));
        $mode = Json::enum($data, 'mode', PasteMeta::CREW_MODES);
        $epoch = $data['epoch'] === null ? null : Json::int($data, 'epoch', 1, 2_147_483_647);
        $entry = Json::nullableString($data, 'entry', Viewer::CREW_ENTRY);
        $root = Json::nullableString($data, 'root', E2eRef::ENVELOPE_ID);
        $members = $mode === 'members';
        if ($members !== ($paste->visibility === 'crew') || ($members && ! $member) || ($members !== ($epoch !== null)) || ($entry !== null && ! $members) || (($entry === null) !== ($root === null))
            || (! $members && $paste->isProtected())) {
            throw CoreUnavailable::malformed('crew_paste');
        }

        return new self($paste, $mode, $epoch, $entry, $root);
    }
}
