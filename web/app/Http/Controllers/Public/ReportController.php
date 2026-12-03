<?php

declare(strict_types=1);

namespace App\Http\Controllers\Public;

use App\Auth\Text;
use App\Core\Actor;
use App\Core\Admin\Data\Report;
use App\Core\CoreClient;
use App\Core\CoreFailure;
use App\Core\CoreUnavailable;
use App\Core\Data\Comment;
use App\Core\Data\Json;
use App\Core\Data\Page;
use App\Core\Data\PasteMeta;
use App\Core\Data\PhotoSet;
use App\Core\Data\Viewer;
use App\Core\PowChallenges;
use App\Http\Controllers\Controller;
use App\Http\Middleware\SecurityHeaders;
use App\Support\Http\FormBack;
use App\Support\Http\Notices;
use App\Support\Metrics;
use App\Support\Nav\Nav;
use App\Support\TextField;
use App\View\JsonScript;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\Http\Response;
use Symfony\Component\HttpFoundation\Response as BaseResponse;

final class ReportController extends Controller
{
    public const REASONS = ['spam', 'malware', 'phishing', 'personal_data', 'copyright', 'harassment', 'illegal', 'other'];

    public const DETAILS_MAX_CHARS = 1000;

    public const COMMENT_PAGES = 10;

    public const DRAFT = 'report_draft';

    public const ATT = '/\A[0-9a-f]{32}\z/';

    private const UUID = '/\A[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\z/';

    public function __construct(
        private readonly CoreClient $core,
        private readonly PowChallenges $pow,
        private readonly Metrics $metrics,
    ) {}

    public function paste(Request $request, string $id): Response
    {
        return $this->form($request, $id, null, null);
    }

    public function comment(Request $request, string $id, string $uuid): Response
    {
        return $this->form($request, $id, $uuid, null);
    }

    public function photo(Request $request, string $id, string $att): Response
    {
        return $this->form($request, $id, null, self::att($att));
    }

    public function store(Request $request, string $id): BaseResponse|RedirectResponse
    {
        $commentId = $request->request->get('comment_id');
        if ($commentId !== null && (! is_string($commentId) || preg_match(self::UUID, $commentId) !== 1)) {
            throw CoreFailure::notFound();
        }

        return $this->file($request, $id, $commentId, null);
    }

    public function storePhoto(Request $request, string $id, string $att): BaseResponse|RedirectResponse
    {
        return $this->file($request, $id, null, self::att($att));
    }

    public static function reviewToken(mixed $value, bool $forComment): string|false|null
    {
        return self::tokenFor($value, $forComment ? 'comment' : 'paste');
    }

    /** @param 'paste'|'comment'|'photo' $target */
    public static function tokenFor(mixed $value, string $target): string|false|null
    {
        if ($value === null || $value === '') {
            return null;
        }
        if (! is_string($value) || preg_match(Report::REVIEW_TOKEN, $value) !== 1) {
            return false;
        }
        $short = mb_strlen($value, '8bit') === Report::COMMENT_TOKEN_CHARS;

        return $short === ($target !== 'paste') ? $value : false;
    }

    private function file(Request $request, string $id, ?string $commentId, ?string $att): BaseResponse|RedirectResponse
    {
        $actor = Actor::fromRequest($request);
        $target = $att !== null ? 'photo' : ($commentId !== null ? 'comment' : 'paste');
        $reason = $request->request->get('reason');
        $raw = $request->request->get('details');
        $field = TextField::block($raw, 0, self::DETAILS_MAX_CHARS);
        $details = $field->value ?? (is_string($raw) && mb_check_encoding($raw, 'UTF-8') ? trim(str_replace("\r\n", "\n", $raw)) : '');
        $draft = ['details' => mb_substr((string) $details, 0, self::DETAILS_MAX_CHARS), 'reason' => is_string($reason) && in_array($reason, self::REASONS, true) ? $reason : ''];

        $errors = [];
        if (! is_string($reason) || ! in_array($reason, self::REASONS, true)) {
            $errors['reason'] = Text::get('public.errors.report_reason');
        }
        if ($field->error === 'too_long') {
            $errors['details'] = Text::get('public.errors.report_details_too_long', ['max' => self::DETAILS_MAX_CHARS]);
        } elseif (! $field->ok()) {
            $errors['details'] = Text::get('public.errors.report_details_invalid');
        }
        $reviewToken = self::tokenFor($request->request->get('review_token'), $target);
        if ($reviewToken === false) {
            $errors['review_token'] = Text::get('public.errors.review_token_invalid');
            $reviewToken = null;
        }
        $pow = null;
        if (! $actor->isUser()) {
            $pow = PowChallenges::solution($request->request->get('pow_challenge'), $request->request->get('pow_nonce'), 'report');
            if ($pow === false) {
                $errors['pow'] = Text::get('public.errors.pow_invalid');
                $pow = null;
            }
        }
        if ($errors !== []) {
            $this->count($target, 'invalid');

            return $this->back($request, $id, $commentId, $att, $errors, $draft);
        }

        $body = [
            'paste_id' => $id,
            'collection_id' => null,
            'comment_id' => $commentId,
            'reason' => $reason,
            'details' => (string) $details,
            'pow' => $pow,
            'review_token' => $reviewToken,
        ];
        if ($att !== null) {
            $body['att_id'] = $att;
        }
        $response = $this->core->post('/reports', $body, $actor);

        if ($response->status === 201) {
            $this->count($target, 'filed');
            Notices::flash($request, $att !== null ? 'photo_report_filed' : 'report_filed');

            return redirect()->route('paste.show', ['id' => $id], 303);
        }
        $code = $response->errorCode();
        if ($response->status === 409 && $code === 'duplicate_report') {
            $this->count($target, 'duplicate');
            Notices::flash($request, 'report_duplicate');

            return redirect()->route('paste.show', ['id' => $id], 303);
        }
        $this->count($target, 'refused');

        return match (true) {
            $response->status === 422 && $code === 'pow_invalid' => $this->back($request, $id, $commentId, $att, ['pow' => Text::get('public.errors.pow_invalid')], $draft),
            $response->status === 422 && isset($response->fieldErrors()['review_token']) => $this->back($request, $id, $commentId, $att, ['review_token' => Text::get('public.errors.review_token_invalid')], $draft),
            $response->status === 422 => $this->back($request, $id, $commentId, $att, ['details' => Text::get('public.errors.report_invalid')], $draft),
            $response->status === 429 => $this->back($request, $id, $commentId, $att, ['reason' => Text::get('public.errors.rate_limited', ['seconds' => max(1, $response->retryAfter() ?? 60)])], $draft, 429),
            default => throw CoreFailure::from($response),
        };
    }

    private function form(Request $request, string $id, ?string $commentId, ?string $att): Response
    {
        $actor = Actor::fromRequest($request);
        $response = $this->core->get('/pastes/'.$id.'/meta', [], $actor);
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }
        $paste = PasteMeta::fromArray(Json::object($response->json, 'paste'));
        $viewer = Viewer::fromArray(Json::object($response->json, 'viewer'));
        if ($paste->id !== $id) {
            throw CoreUnavailable::malformed('paste');
        }
        if ($commentId === null && ! $viewer->canReport) {
            throw CoreFailure::forbidden('report_forbidden');
        }
        $photos = null;
        if ($att !== null) {
            $photos = PhotoSet::from($response->json, $paste);
            if ($photos === null || ! $photos->has($att)) {
                throw CoreFailure::notFound();
            }
        }
        $draft = $request->session()->get(self::DRAFT);
        $envelope = null;
        $commentEnvelope = null;
        if ($paste->isV2()) {
            if ($commentId === null) {
                $content = $this->core->get('/pastes/'.$id.'/content', [], $actor);
                $envelope = $content->ok() ? Json::string($content->json, 'content', '/\A[A-Za-z0-9_-]+\z/', 2_097_152) : null;
            } else {
                $commentEnvelope = $this->commentEnvelope($id, $commentId, $actor);
            }
        }
        $attachable = $envelope !== null || $commentEnvelope !== null;
        if ($attachable) {
            SecurityHeaders::allowCryptoWorker($request);
        }
        if ($attachable || $paste->encrypted || $paste->isProtected() || ($photos !== null && $photos->world === PhotoSet::E2E)) {
            Nav::classify($request, 'protected');
        }
        if ($photos !== null && $photos->world === PhotoSet::E2E) {
            SecurityHeaders::allowBlobImages($request);
        }

        return response()->view('paste.report', [
            'paste' => $paste,
            'commentId' => $commentId,
            'att' => $att,
            'attachable' => $attachable,
            'envelope' => $envelope === null ? null : JsonScript::encode($envelope),
            'commentEnvelope' => $commentEnvelope === null ? null : JsonScript::encode($commentEnvelope),
            'photosIsland' => $photos?->island(),
            'cryptoWorker' => $attachable,
            'target' => $att !== null ? 'photo' : ($commentId === null ? 'paste' : 'comment'),
            'reasons' => self::REASONS,
            'draftReason' => is_array($draft) && is_string($draft['reason'] ?? null) ? $draft['reason'] : '',
            'draftDetails' => is_array($draft) && is_string($draft['details'] ?? null) ? $draft['details'] : '',
            'challenge' => $actor->isUser() ? null : $this->pow->issue('report', $actor),
            'guest' => ! $actor->isUser(),
        ]);
    }

    private function commentEnvelope(string $id, string $commentId, Actor $actor): ?string
    {
        $cursor = null;
        for ($page = 0; $page < self::COMMENT_PAGES; $page++) {
            $query = ['limit' => 100] + ($cursor === null ? [] : ['after' => $cursor]);
            $response = $this->core->get('/pastes/'.$id.'/comments', $query, $actor);
            if (! $response->ok()) {
                return null;
            }
            $comments = Page::fromArray($response->json, Comment::listFrom(...));
            foreach ($comments->items as $comment) {
                if ($comment->id === $commentId) {
                    return $comment->pasteId === $id ? $comment->envelope : null;
                }
            }
            $cursor = $comments->next;
            if ($cursor === null) {
                return null;
            }
        }

        return null;
    }

    private static function att(string $att): string
    {
        if (preg_match(self::ATT, $att) !== 1) {
            throw CoreFailure::notFound();
        }

        return $att;
    }

    private function count(string $target, string $result): void
    {
        $this->metrics->increment('doxland_web_social_total', ['action' => 'report_'.$target, 'result' => $result]);
    }

    /**
     * @param  array<string, string>  $errors
     * @param  array{details: string, reason: string}  $draft
     */
    private function back(Request $request, string $id, ?string $commentId, ?string $att, array $errors, array $draft, int $status = 422): BaseResponse|RedirectResponse
    {
        $url = match (true) {
            $att !== null => route('photo.report', ['id' => $id, 'att' => $att]),
            $commentId !== null => route('comment.report', ['id' => $id, 'uuid' => $commentId]),
            default => route('paste.report', ['id' => $id]),
        };

        return FormBack::to($request, $url, $errors, [self::DRAFT => $draft], fn (): Response => $this->form($request, $id, $commentId, $att), $status);
    }
}
