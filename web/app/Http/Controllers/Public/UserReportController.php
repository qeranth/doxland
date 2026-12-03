<?php

declare(strict_types=1);

namespace App\Http\Controllers\Public;

use App\Auth\Text;
use App\Core\Actor;
use App\Core\CoreClient;
use App\Core\CoreFailure;
use App\Core\PowChallenges;
use App\Http\Controllers\Controller;
use App\Support\Http\FormBack;
use App\Support\Http\Notices;
use App\Support\TextField;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\Http\Response;
use Symfony\Component\HttpFoundation\Response as BaseResponse;

final class UserReportController extends Controller
{
    public const REASONS = ['harassment', 'spam', 'impersonation', 'other'];

    public const DRAFT = 'user_report_draft';

    public function __construct(
        private readonly CoreClient $core,
        private readonly PowChallenges $pow,
    ) {}

    public function show(Request $request, string $username): Response
    {
        $member = PeopleController::member($username);
        $actor = Actor::fromRequest($request);
        if ($actor->userId === $member->id) {
            throw CoreFailure::forbidden('report_forbidden');
        }
        $draft = $request->session()->get(self::DRAFT);

        return response()->view('user.report', [
            'username' => $member->username,
            'target' => 'user',
            'reasons' => self::REASONS,
            'draftReason' => is_array($draft) && is_string($draft['reason'] ?? null) ? $draft['reason'] : '',
            'draftDetails' => is_array($draft) && is_string($draft['details'] ?? null) ? $draft['details'] : '',
            'challenge' => $actor->isUser() ? null : $this->pow->issue('report', $actor),
            'guest' => ! $actor->isUser(),
            'noindex' => true,
        ]);
    }

    public function store(Request $request, string $username): BaseResponse|RedirectResponse
    {
        $member = PeopleController::member($username);
        $actor = Actor::fromRequest($request);
        if ($actor->userId === $member->id) {
            throw CoreFailure::forbidden('report_forbidden');
        }
        $reason = $request->request->get('reason');
        $raw = $request->request->get('details');
        $field = TextField::block($raw, 0, ReportController::DETAILS_MAX_CHARS);
        $details = $field->value ?? (is_string($raw) && mb_check_encoding($raw, 'UTF-8') ? trim(str_replace("\r\n", "\n", $raw)) : '');
        $errors = [];
        if (! is_string($reason) || ! in_array($reason, self::REASONS, true)) {
            $errors['reason'] = Text::get('public.errors.report_reason');
        }
        if ($field->error === 'too_long') {
            $errors['details'] = Text::get('public.errors.report_details_too_long', ['max' => ReportController::DETAILS_MAX_CHARS]);
        } elseif (! $field->ok()) {
            $errors['details'] = Text::get('public.errors.report_details_invalid');
        }
        $pow = null;
        if (! $actor->isUser()) {
            $pow = PowChallenges::solution($request->request->get('pow_challenge'), $request->request->get('pow_nonce'), 'report');
            if ($pow === false) {
                $errors['pow'] = Text::get('public.errors.pow_invalid');
                $pow = null;
            }
        }
        $draft = ['details' => mb_substr((string) $details, 0, ReportController::DETAILS_MAX_CHARS), 'reason' => is_string($reason) ? $reason : ''];
        if ($errors !== []) {
            return $this->back($request, $member->username, $errors, $draft);
        }
        $response = $this->core->post('/reports', [
            'target' => 'user',
            'user_id' => $member->id,
            'paste_id' => null,
            'collection_id' => null,
            'comment_id' => null,
            'reason' => $reason,
            'details' => (string) $details,
            'pow' => $pow,
            'review_token' => null,
        ], $actor);
        if ($response->status === 201 || ($response->status === 409 && $response->errorCode() === 'duplicate_report')) {
            Notices::flash($request, $response->status === 201 ? 'report_filed' : 'report_duplicate');

            return redirect()->route('user.show', ['username' => $member->username], 303);
        }
        $code = $response->errorCode();

        return match (true) {
            $response->status === 422 && $code === 'pow_invalid' => $this->back($request, $member->username, ['pow' => Text::get('public.errors.pow_invalid')], $draft),
            $response->status === 422 => $this->back($request, $member->username, ['details' => Text::get('public.errors.report_invalid')], $draft),
            $response->status === 429 => $this->back($request, $member->username, ['reason' => Text::get('public.errors.rate_limited', ['seconds' => max(1, $response->retryAfter() ?? 60)])], $draft, 429),
            default => throw CoreFailure::from($response),
        };
    }

    /**
     * @param  array<string, string>  $errors
     * @param  array{details: string, reason: string}  $draft
     */
    private function back(Request $request, string $username, array $errors, array $draft, int $status = 422): BaseResponse|RedirectResponse
    {
        return FormBack::to($request, route('user.report', ['username' => $username]), $errors, [self::DRAFT => $draft], fn (): Response => $this->show($request, $username), $status);
    }
}
