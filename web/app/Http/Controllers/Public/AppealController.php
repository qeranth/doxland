<?php

declare(strict_types=1);

namespace App\Http\Controllers\Public;

use App\Core\Actor;
use App\Core\CoreClient;
use App\Core\CoreFailure;
use App\Core\CoreUnavailable;
use App\Core\Data\Appeal;
use App\Core\Data\Json;
use App\Core\Data\PasteMeta;
use App\Http\Controllers\Controller;
use App\Support\FormClaim;
use App\Support\FormTokens;
use App\Support\TextField;
use App\View\Text;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\Http\Response;

final class AppealController extends Controller
{
    public function __construct(
        private readonly CoreClient $core,
        private readonly FormTokens $tokens,
    ) {}

    public const DRAFT = 'appeal_draft';

    public function show(Request $request, string $id): Response
    {
        $draft = $request->session()->get(self::DRAFT);

        return $this->form($request, $id, is_string($draft) ? mb_substr($draft, 0, Appeal::REASON_MAX) : '');
    }

    public function store(Request $request, string $id): RedirectResponse
    {
        $session = $request->session();
        $raw = $request->request->get('reason');
        $reason = TextField::block($raw, Appeal::REASON_MIN, Appeal::REASON_MAX);
        $draft = is_string($raw) && mb_check_encoding($raw, 'UTF-8') ? mb_substr(str_replace("\r\n", "\n", $raw), 0, Appeal::REASON_MAX) : '';
        $token = $request->request->get(FormTokens::FIELD);
        if (! $reason->ok()) {
            $this->tokens->discard('appeal', $token);
            $key = $reason->error === 'too_long' ? 'too_long' : ($reason->error === 'required' || $reason->error === 'too_short' ? 'too_short' : 'invalid');

            return $this->back($id, Text::get('public.appeal.errors.'.$key, ['min' => Appeal::REASON_MIN, 'max' => Appeal::REASON_MAX]), $draft);
        }
        $claim = $this->tokens->claim('appeal', $token);
        if ($claim->status === FormClaim::DONE) {
            $session->flash('notice', ['type' => 'info', 'text' => Text::get('validation.forms.appeal_already_filed')]);

            return redirect()->route('account.appeals', [], 303);
        }
        if (! $claim->isAcquired()) {
            return $this->back($id, Text::get('validation.codes.'.($claim->status === FormClaim::PENDING ? 'submission_pending' : 'form_expired')), $draft);
        }
        try {
            $response = $this->core->post('/pastes/'.$id.'/appeal', ['reason' => (string) $reason->value], Actor::fromRequest($request));
        } catch (CoreUnavailable $exception) {
            $this->tokens->release($claim, true);

            throw $exception;
        }
        if ($response->status === 201) {
            $appeal = Appeal::fromArray(Json::object($response->json, 'appeal'));
            if ($appeal->pasteId !== $id) {
                $this->tokens->release($claim, false);

                throw CoreUnavailable::malformed('appeal');
            }
            $this->tokens->complete($claim, $appeal->id);
            $session->flash('notice', ['type' => 'ok', 'text' => Text::get('public.appeal.filed')]);

            return redirect()->route('account.appeals', [], 303);
        }
        $this->tokens->release($claim, false);
        $code = $response->errorCode();
        if ($response->status === 409 && $code === 'appeal_exists') {
            $session->flash('notice', ['type' => 'info', 'text' => Text::get('validation.codes.appeal_exists')]);

            return redirect()->route('account.appeals', [], 303);
        }

        return match (true) {
            $response->status === 409 && $code === 'not_appealable' => $this->back($id, Text::get('public.appeal.errors.not_appealable'), $draft),
            $response->status === 422 => $this->back($id, Text::get('public.appeal.errors.invalid', ['min' => Appeal::REASON_MIN, 'max' => Appeal::REASON_MAX]), $draft),
            $response->status === 429 => $this->back($id, Text::get('public.errors.rate_limited', ['seconds' => max(1, $response->retryAfter() ?? 60)]), $draft),
            default => throw CoreFailure::from($response),
        };
    }

    private function back(string $id, string $message, string $draft): RedirectResponse
    {
        return redirect()->route('paste.appeal', ['id' => $id], 303)
            ->withErrors(['reason' => $message])
            ->with(self::DRAFT, $draft);
    }

    private function form(Request $request, string $id, string $reason): Response
    {
        $actor = Actor::fromRequest($request);
        $response = $this->core->get('/pastes/'.$id.'/appeal', [], $actor);
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }
        $appeal = $response->json['appeal'] ?? null;
        $latest = $appeal === null ? null : Appeal::fromArray(Json::asObject($appeal, 'appeal'));
        if ($latest !== null && $latest->pasteId !== $id) {
            throw CoreUnavailable::malformed('appeal');
        }
        $appealable = Json::bool($response->json, 'appealable');
        if (! $appealable && $latest === null) {
            throw CoreFailure::conflict('not_appealable');
        }

        return response()->view('paste.appeal', [
            'pasteId' => $id,
            'paste' => $this->paste($id, $actor),
            'appeal' => $latest,
            'appealable' => $appealable,
            'against' => Json::nullableEnum($response->json, 'against', Appeal::AGAINST),
            'formToken' => $appealable ? $this->tokens->issue('appeal') : null,
            'draft' => $reason,
            'values' => ['reason' => $reason],
            'fieldErrors' => [],
            'minReason' => Appeal::REASON_MIN,
            'maxReason' => Appeal::REASON_MAX,
            'noindex' => true,
        ]);
    }

    private function paste(string $id, Actor $actor): ?PasteMeta
    {
        try {
            $response = $this->core->get('/pastes/'.$id.'/meta', [], $actor);
        } catch (CoreUnavailable) {
            return null;
        }
        if (! $response->ok()) {
            return null;
        }
        $paste = PasteMeta::fromArray(Json::object($response->json, 'paste'));

        return $paste->id === $id ? $paste : null;
    }
}
