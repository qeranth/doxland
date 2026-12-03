<?php

declare(strict_types=1);

namespace App\Http\Controllers\Public;

use App\Core\Actor;
use App\Core\CoreClient;
use App\Core\CoreFailure;
use App\Core\CoreResponse;
use App\Core\CoreUnavailable;
use App\Core\Data\Json;
use App\Core\Data\PasteMeta;
use App\Core\Data\Revision;
use App\Http\Controllers\Controller;
use App\Http\Middleware\SecurityHeaders;
use App\Http\Middleware\StartSession;
use App\Support\Http\Conditional;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\Http\Response;

final class PasteActionController extends Controller
{
    public const DELETE_TOKEN = '/\Adlt_[A-Za-z0-9_-]{43}\z/';

    public function __construct(
        private readonly CoreClient $core,
        private readonly PasteCreateController $creator,
    ) {}

    public function download(Request $request, string $id): Response
    {
        $result = $this->content($request, $id);
        if ($result instanceof CoreResponse) {
            throw $this->refusal($result, 'download');
        }
        [$paste, $text, $json] = $result;
        if ($paste->id !== $id) {
            throw CoreUnavailable::malformed('paste');
        }
        if ($paste->encrypted || $paste->isEphemeral()) {
            throw CoreFailure::conflict($paste->encrypted ? 'download_encrypted' : 'download_burn');
        }
        $etag = Json::nullableString($json, 'etag', '/\A[A-Za-z0-9_-]{22}\z/');
        $headers = [
            'Content-Type' => 'text/plain; charset=utf-8',
            'Content-Security-Policy' => "sandbox; default-src 'none'; frame-ancestors 'none'",
            'Content-Disposition' => 'attachment; filename="'.$paste->id.'.txt"',
            'X-Content-Type-Options' => 'nosniff',
            'Cache-Control' => 'no-store, private',
            'Referrer-Policy' => 'no-referrer',
            'Cross-Origin-Resource-Policy' => 'same-origin',
            'Accept-Ranges' => 'none',
        ];
        if ($etag === null) {
            return response($text, 200, $headers);
        }

        $request->attributes->set(SecurityHeaders::OWN_CACHE_CONTROL, true);
        $validators = [
            'ETag' => Conditional::quote($etag),
            'Last-Modified' => Conditional::httpDate($paste->lastModified()),
            'Cache-Control' => 'private, max-age=0, must-revalidate',
        ];
        $headers = $validators + ['Accept-Ranges' => 'bytes'] + $headers;
        $ifNoneMatch = $request->headers->get('If-None-Match');
        $notModified = $ifNoneMatch !== null && Conditional::entityTags($ifNoneMatch) !== null
            ? Conditional::noneMatch($ifNoneMatch, $etag)
            : Conditional::notModifiedSince($request->headers->get('If-Modified-Since'), $paste->lastModified());
        if ($notModified) {
            $request->attributes->set(SecurityHeaders::LAST_MODIFIED, $validators['Last-Modified']);

            return response('', 304, $validators + [
                'Content-Security-Policy' => $headers['Content-Security-Policy'],
                'X-Content-Type-Options' => 'nosniff',
            ]);
        }

        $size = mb_strlen($text, '8bit');
        $range = Conditional::rangeApplies($request->headers->get('If-Range'), $etag)
            ? Conditional::range($request->headers->get('Range'), $size)
            : null;
        if ($range === Conditional::UNSATISFIABLE) {
            return response('', 416, ['Content-Range' => 'bytes */'.$size, 'Content-Type' => 'text/plain; charset=utf-8'] + $headers);
        }
        if (is_array($range)) {
            [$first, $last] = $range;

            return response(mb_substr($text, $first, $last - $first + 1, '8bit'), 206, ['Content-Range' => 'bytes '.$first.'-'.$last.'/'.$size] + $headers);
        }

        return response($text, 200, $headers);
    }

    public function fork(Request $request, string $id): Response|RedirectResponse
    {
        $revision = $request->request->get('revision');
        if ($revision !== null && (! is_string($revision) || preg_match('/\A'.RevisionController::REVISION.'\z/', $revision) !== 1)) {
            throw CoreFailure::notFound();
        }
        $actor = Actor::fromRequest($request);
        $session = $request->session();
        $response = $revision === null
            ? $this->core->get('/pastes/'.$id.'/content', [], $actor)
            : $this->core->get('/pastes/'.$id.'/revisions/'.$revision.'/content', [], $actor);
        if (! $response->ok()) {
            throw $this->refusal($response, 'fork');
        }
        $paste = PasteMeta::fromArray(Json::object($response->json, 'paste'));
        if ($paste->id !== $id) {
            throw CoreUnavailable::malformed('paste');
        }
        $rev = $paste->revision;
        $title = $paste->title;
        $syntax = $paste->syntax;
        $display = $paste->display;
        $detected = $paste->syntaxDetected;
        if ($revision !== null) {
            $meta = Revision::fromArray(Json::object($response->json, 'revision'));
            if ($meta->pasteId !== $id || $meta->revision !== (int) $revision || $meta->isRemoved()) {
                throw CoreUnavailable::malformed('revision');
            }
            $rev = $meta->revision;
            $title = $meta->title;
            $syntax = $meta->syntax;
            $display = $meta->display;
            $detected = $meta->syntaxDetected;
        }
        if ($paste->isEphemeral()) {
            throw CoreFailure::conflict('fork_burn');
        }
        if ($paste->status !== 'active') {
            throw CoreFailure::conflict('not_forkable');
        }
        $text = Json::string($response->json, 'content', null, 2_097_152);
        $draft = [
            'fork_of' => $paste->id,
            'fork_rev' => $rev,
            'title' => $paste->encrypted ? '' : $title,
            'display' => $paste->encrypted ? 'auto' : $display,
            'syntax' => $paste->encrypted ? 'text' : PasteCreateController::formSyntax($display, $syntax, $detected),
            'visibility' => self::forkVisibility($paste, $actor->isUser()),
            'content' => $paste->encrypted ? '' : $text,
            'envelope' => $paste->encrypted ? $text : null,
            'encrypted' => $paste->encrypted,
        ];
        if (StartSession::isEphemeral($request)) {
            $session->now('fork_draft', $draft);

            return $this->creator->create($request);
        }
        $session->flash('fork_draft', $draft);

        return redirect()->route('paste.new', [], 303);
    }

    public static function forkVisibility(PasteMeta $paste, bool $signedIn): string
    {
        $visibility = match ($paste->visibilityRank()) {
            0 => 'private',
            1 => 'unlisted',
            default => 'public',
        };

        return $visibility === 'private' && ! $signedIn ? 'unlisted' : $visibility;
    }

    public function token(Request $request, string $id): Response
    {
        $flash = $request->session()->get('delete_token');
        $token = null;
        if (is_array($flash) && ($flash['paste_id'] ?? null) === $id) {
            $candidate = $flash['token'] ?? null;
            $token = is_string($candidate) && preg_match(self::DELETE_TOKEN, $candidate) === 1 ? $candidate : null;
        }

        [$protected, $password] = $this->protection($request, $id);

        return response()->view('paste.token', [
            'id' => $id,
            'token' => $token,
            'protected' => $protected,
            'password' => $password,
        ]);
    }

    /** @return array{bool, bool} */
    private function protection(Request $request, string $id): array
    {
        $created = $request->session()->get('created');
        if (is_array($created) && ($created['paste_id'] ?? null) === $id && is_bool($created['protected'] ?? null)) {
            return [$created['protected'], $created['protected'] && ($created['password'] ?? false) === true];
        }
        try {
            $response = $this->core->get('/pastes/'.$id.'/meta', [], Actor::fromRequest($request));
        } catch (CoreUnavailable) {
            return [false, false];
        }
        if (! $response->ok()) {
            return [false, false];
        }
        $paste = PasteMeta::fromArray(Json::object($response->json, 'paste'));
        if ($paste->id !== $id || ! $paste->isProtected()) {
            return [false, false];
        }

        return [true, $paste->e2e?->mode === 'key_passphrase'];
    }

    /** @return array{0: PasteMeta, 1: string, 2: array<string, mixed>}|CoreResponse */
    private function content(Request $request, string $id): array|CoreResponse
    {
        $response = $this->core->get('/pastes/'.$id.'/content', [], Actor::fromRequest($request));
        if (! $response->ok()) {
            return $response;
        }

        return [
            PasteMeta::fromArray(Json::object($response->json, 'paste')),
            Json::string($response->json, 'content', null, 2_097_152),
            $response->json,
        ];
    }

    private function refusal(CoreResponse $response, string $action): CoreFailure
    {
        $code = $response->errorCode();
        if ($response->status === 403 && $code === 'password_required') {
            return CoreFailure::conflict($action.'_locked');
        }
        if ($response->status === 409 && in_array($code, PasteViewController::CONFIRMATIONS, true)) {
            return CoreFailure::conflict($action.'_burn');
        }

        return CoreFailure::from($response);
    }
}
