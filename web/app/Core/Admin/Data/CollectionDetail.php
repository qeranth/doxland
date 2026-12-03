<?php

declare(strict_types=1);

namespace App\Core\Admin\Data;

use App\Core\CoreUnavailable;
use App\Core\Data\CollectionPage;
use App\Core\Data\Json;
use App\Core\Data\Note;

final readonly class CollectionDetail
{
    /**
     * @param  list<Report>  $reports
     * @param  list<Note>  $notes
     */
    public function __construct(
        public CollectionPage $page,
        public array $reports,
        public array $notes,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data, int $page): self
    {
        $collectionPage = CollectionPage::staffFromArray($data, $page);
        $reports = Report::listFrom(Json::list($data, 'reports'));
        foreach ($reports as $report) {
            if ($report->collectionId !== $collectionPage->collection->id) {
                throw CoreUnavailable::malformed('report');
            }
        }

        return new self($collectionPage, $reports, Note::listFrom(Json::list($data, 'notes')));
    }
}
