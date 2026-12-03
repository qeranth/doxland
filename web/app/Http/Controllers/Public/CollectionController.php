<?php

declare(strict_types=1);

namespace App\Http\Controllers\Public;

use App\Core\Actor;
use App\Core\CollectionApi;
use App\Core\CoreClient;
use App\Core\CoreFailure;
use App\Core\Data\Collection;
use App\Core\PowChallenges;
use App\Http\Controllers\Controller;
use App\Models\User;
use App\Support\Http\FormBack;
use App\Support\Http\Notices;
use App\Support\TextField;
use App\View\Text;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\Http\Response;
use Symfony\Component\HttpFoundation\Response as BaseResponse;

final class CollectionController extends Controller
{
    public const DRAFT = 'collection_report_draft';

    public function __construct(
        private readonly CoreClient $core,
        private readonly CollectionApi $collections,
        private readonly PowChallenges $pow,
    ) {}

    public function show(Request $request, string $id, ?string $n = null): Response
    {
        $page = $n === null ? 1 : self::pageNumber($n);
        $collection = $this->collections->page(Actor::fromRequest($request), $id, $page);
        $visible = $collection->collection;

        return response()->view('collection.show', [
            'page' => $collection,
            'collection' => $visible,
            'viewer' => $collection->viewer,
            'items' => $collection->items,
            'pages' => $collection->pages,
            'previous' => $page > 1 ? self::pageUrl($id, $page - 1) : null,
            'next' => $page < $collection->pages ? self::pageUrl($id, $page + 1) : null,
            'feedUrl' => $visible->visibility === 'private' ? null : route('feed.collection', ['id' => $id]),
            'noindex' => $visible->visibility !== 'public' || $visible->isHidden(),
        ]);
    }

    public function report(Request $request, string $id): Response
    {
        $actor = Actor::fromRequest($request);
        $collection = $this->collections->page($actor, $id, 1);
        if ($collection->viewer->isOwner || ! $collection->viewer->canReport) {
            throw CoreFailure::forbidden('report_forbidden');
        }
        $draft = $request->session()->get(self::DRAFT);

        return response()->view('collection.report', [
            'collection' => $collection->collection,
            'target' => 'collection',
            'reasons' => ReportController::REASONS,
            'draftReason' => is_array($draft) && is_string($draft['reason'] ?? null) ? $draft['reason'] : '',
            'draftDetails' => is_array($draft) && is_string($draft['details'] ?? null) ? $draft['details'] : '',
            'challenge' => $actor->isUser() ? null : $this->pow->issue('report', $actor),
            'guest' => ! $actor->isUser(),
            'noindex' => true,
        ]);
    }

    public function storeReport(Request $request, string $id): BaseResponse|RedirectResponse
    {
        $actor = Actor::fromRequest($request);
        $reason = $request->request->get('reason');
        $details = TextField::block($request->request->get('details'), 0, ReportController::DETAILS_MAX_CHARS);
        $errors = [];
        if (! is_string($reason) || ! in_array($reason, ReportController::REASONS, true)) {
            $errors['reason'] = Text::get('public.errors.report_reason');
        }
        if (! $details->ok()) {
            $errors['details'] = $details->error === 'too_long'
                ? Text::get('public.errors.report_details_too_long', ['max' => ReportController::DETAILS_MAX_CHARS])
                : Text::get('public.errors.report_details_invalid');
        }
        $pow = null;
        if (! $actor->isUser()) {
            $pow = PowChallenges::solution($request->request->get('pow_challenge'), $request->request->get('pow_nonce'), 'report');
            if ($pow === false) {
                $errors['pow'] = Text::get('public.errors.pow_invalid');
                $pow = null;
            }
        }
        $draft = ['details' => mb_substr((string) $details->value, 0, ReportController::DETAILS_MAX_CHARS), 'reason' => is_string($reason) ? $reason : ''];
        if ($errors !== []) {
            return $this->back($request, $id, $errors, $draft);
        }
        $response = $this->core->post('/reports', [
            'paste_id' => null,
            'collection_id' => $id,
            'comment_id' => null,
            'reason' => $reason,
            'details' => (string) $details->value,
            'pow' => $pow,
            'review_token' => null,
        ], $actor);
        $code = $response->errorCode();
        if ($response->status === 201 || ($response->status === 409 && $code === 'duplicate_report')) {
            Notices::flash($request, $response->status === 201 ? 'collection_report_filed' : 'report_duplicate');

            return redirect()->route('collection.show', ['id' => $id], 303);
        }

        return match (true) {
            $response->status === 422 && $code === 'pow_invalid' => $this->back($request, $id, ['pow' => Text::get('public.errors.pow_invalid')], $draft),
            $response->status === 422 => $this->back($request, $id, ['details' => Text::get('public.errors.report_invalid')], $draft),
            $response->status === 429 => $this->back($request, $id, ['reason' => Text::get('public.errors.rate_limited', ['seconds' => max(1, $response->retryAfter() ?? 60)])], $draft, 429),
            default => throw CoreFailure::from($response),
        };
    }

    public function ofUser(Request $request, string $username, ?string $cursor = null): Response
    {
        $user = User::query()->where('username', $username)->first();
        if (! $user instanceof User) {
            throw CoreFailure::notFound();
        }
        $page = $this->collections->ofUser(Actor::fromRequest($request), $user->id, $cursor);

        return response()->view('user.collections', [
            'profile' => $user,
            'username' => $user->username,
            'collections' => array_values(array_filter($page->items, static fn (Collection $collection): bool => $collection->visibility === 'public' && ! $collection->isHidden())),
            'isFirst' => $cursor === null,
            'next' => $page->next !== null ? route('user.collections.after', ['username' => $user->username, 'cursor' => $page->next]) : null,
        ]);
    }

    public static function pageNumber(string $value): int
    {
        if (preg_match('/\A(?:[2-9]|10)\z/', $value) !== 1) {
            throw CoreFailure::notFound();
        }

        return (int) $value;
    }

    private static function pageUrl(string $id, int $page): string
    {
        return $page === 1 ? route('collection.show', ['id' => $id]) : route('collection.page', ['id' => $id, 'n' => $page]);
    }

    /**
     * @param  array<string, string>  $errors
     * @param  array{details: string, reason: string}  $draft
     */
    private function back(Request $request, string $id, array $errors, array $draft, int $status = 422): BaseResponse|RedirectResponse
    {
        return FormBack::to($request, route('collection.report', ['id' => $id]), $errors, [self::DRAFT => $draft], fn (): Response => $this->report($request, $id), $status);
    }
}
