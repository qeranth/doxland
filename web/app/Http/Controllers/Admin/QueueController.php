<?php

declare(strict_types=1);

namespace App\Http\Controllers\Admin;

use App\Auth\AdminAudit;
use App\Core\Admin\Data\Flag;
use App\Core\Admin\Data\ModStats;
use App\Core\Admin\Data\Report;
use App\Core\Admin\Moderation;
use App\Core\CoreClient;
use App\Core\CoreFailure;
use App\Core\CoreUnavailable;
use App\Core\Data\Appeal;
use App\Core\Data\ModContest;
use App\Core\Data\PhotoReview;
use App\Core\MediaApi;
use App\Core\SocialApi;
use App\Http\Controllers\Public\BrowseController;
use App\Http\ViewData\QueueItem;
use App\Support\Metrics;
use App\Support\Typed;
use App\Support\ValkeyHealth;
use Illuminate\Contracts\Cache\Repository as Cache;
use Illuminate\Http\Request;
use Illuminate\View\View;

final class QueueController extends AdminController
{
    public const SHOWN = 30;

    public function __construct(
        Moderation $moderation,
        AdminAudit $audit,
        Cache $cache,
        ValkeyHealth $valkey,
        private readonly SocialApi $social,
        private readonly MediaApi $media,
        private readonly Metrics $metrics,
        private readonly CoreClient $core,
    ) {
        parent::__construct($moderation, $audit, $cache, $valkey);
    }

    public function __invoke(Request $request): View
    {
        $actor = $this->actor($request);
        $weeks = [BrowseController::previousWeek(), BrowseController::currentWeek()];
        $sources = $this->core->concurrently([
            'reports' => fn (): array => $this->moderation->reports($actor, 'open', null, null, self::SHOWN)->items,
            'flags' => fn (): array => $this->moderation->flags($actor, 'open', null)->items,
            'appeals' => fn (): array => $this->moderation->appeals($actor, 'open', null)->items,
            'previous' => fn (): ?ModContest => $this->contest($request, $weeks[0]),
            'current' => fn (): ?ModContest => $this->contest($request, $weeks[1]),
            'photos' => fn (): array => $this->photos($request),
            'stats' => fn (): ModStats => $this->moderation->stats($actor),
        ]);
        $items = [];
        $reports = Typed::listOf($sources['reports'], Report::class);
        $names = self::usernames(array_map(static fn ($report): ?string => $report->reporterId, $reports));
        foreach (array_slice($reports, 0, self::SHOWN) as $report) {
            $items[] = new QueueItem(
                'report',
                $report->reason,
                '',
                QueueItem::reportRank($report->reason),
                $report->createdAt,
                null,
                $report->reporterId === null ? null : ($names[$report->reporterId] ?? null),
                route('admin.reports.show', ['uuid' => $report->id]),
            );
        }
        foreach (array_slice(Typed::listOf($sources['flags'], Flag::class), 0, self::SHOWN) as $flag) {
            $items[] = new QueueItem('flag', $flag->flagType, $flag->severity, QueueItem::flagRank($flag->severity), $flag->createdAt, null, null, route('admin.flags.show', ['uuid' => $flag->id]));
        }
        $appeals = Typed::listOf($sources['appeals'], Appeal::class);
        foreach (array_slice($appeals, 0, self::SHOWN) as $appeal) {
            $items[] = new QueueItem('appeal', $appeal->against, '', 15, $appeal->createdAt, $appeal->paste?->title, null, route('admin.appeals.show', ['uuid' => $appeal->id]));
        }
        $held = 0;
        foreach ([Typed::nullable($sources['previous'], ModContest::class), Typed::nullable($sources['current'], ModContest::class)] as $contest) {
            if ($contest === null) {
                continue;
            }
            $held += count($contest->held);
            foreach (array_slice($contest->held, 0, self::SHOWN) as $vote) {
                $items[] = new QueueItem('vote', $contest->contest->week, '', 25, $vote['castAt'], null, null, route('admin.contests.week', ['week' => $contest->contest->week]));
            }
        }
        $photos = Typed::listOf($sources['photos'], PhotoReview::class);
        foreach (array_slice($photos, 0, self::SHOWN) as $photo) {
            $items[] = new QueueItem('photo', $photo->holdReason ?? $photo->state, '', QueueItem::photoRank($photo->holdReason), $photo->createdAt, $photo->paste->title, null,
                route('admin.photos.show', ['id' => $photo->paste->id, 'position' => $photo->position]));
        }
        $stats = Typed::of($sources['stats'], ModStats::class);
        $this->primeCounts($stats);

        return $this->page('admin.queue', [
            'items' => QueueItem::ordered($items, self::SHOWN),
            'counts' => [
                'reports' => $stats->openReports,
                'flags' => $stats->openFlags,
                'appeals' => $stats->openAppeals ?? count($appeals),
                'held' => $held,
                'photos' => $stats->heldPhotos ?? count($photos),
            ],
        ], $request);
    }

    private function contest(Request $request, string $week): ?ModContest
    {
        try {
            return $this->social->modContest($this->actor($request), $week);
        } catch (CoreUnavailable|CoreFailure $exception) {
            $this->metrics->degraded('core', 'queue_contest', $exception);

            return null;
        }
    }

    /** @return list<PhotoReview> */
    private function photos(Request $request): array
    {
        try {
            return $this->media->queue($this->actor($request), null)->items;
        } catch (CoreUnavailable|CoreFailure $exception) {
            $this->metrics->degraded('core', 'queue_photos', $exception);

            return [];
        }
    }
}
