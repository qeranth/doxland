<?php

declare(strict_types=1);

namespace App\Http\Controllers\Account;

use App\Core\Actor;
use App\Core\Data\Json;
use App\Core\MessagesApi;
use App\Http\Controllers\Controller;
use App\Support\Http\JsonBody;
use App\Support\Http\JsonErrors;
use App\Support\Http\Secrets;
use App\Support\Metrics;
use Illuminate\Http\JsonResponse;
use Illuminate\Http\Request;

final class DmProxyController extends Controller
{
    public const PATH = '[A-Za-z0-9_/-]{1,200}';

    public const TOKEN = '/\A[A-Za-z0-9_-]{43}\z/';

    public function __construct(
        private readonly MessagesApi $messages,
        private readonly Metrics $metrics,
    ) {}

    public function __invoke(Request $request, string $path): JsonResponse
    {
        $method = $request->getMethod();
        $proxy = MessagesApi::proxyName($path);
        if (str_contains($path, '//') || ! MessagesApi::allowed($method, $path)) {
            $this->count($proxy, 'refused');

            return JsonErrors::code(404, 'not_found');
        }
        $body = [];
        if ($method === 'POST' || $method === 'PUT') {
            $parsed = $request->getContent() === '' ? [] : JsonBody::object($request, MessagesApi::MAX_BODY_BYTES, 16);
            if ($parsed === null) {
                $this->count($proxy, 'refused');

                return JsonErrors::code(mb_strlen($request->getContent(), '8bit') > MessagesApi::MAX_BODY_BYTES ? 413 : 422, 'invalid');
            }
            $body = $parsed;
        } elseif ($request->getContent() !== '') {
            $this->count($proxy, 'refused');

            return JsonErrors::code(422, 'invalid');
        }
        $response = $this->messages->proxy($method, $path, $body, Actor::fromRequest($request));
        $this->count($proxy, $response->status >= 200 && $response->status < 300 ? '2xx' : intdiv($response->status, 100).'xx');
        if (! $response->ok()) {
            return JsonErrors::of($response);
        }
        if (MessagesApi::secret($method, $path)) {
            Secrets::carry($request, 'identity');
        }

        return response()->json($response->status === 204 ? (object) [] : $response->json, $response->status === 204 ? 200 : $response->status, ['Cache-Control' => 'no-store, private']);
    }

    public function liveToken(Request $request): JsonResponse
    {
        $body = JsonBody::object($request, 256, 2);
        $device = $body['device'] ?? null;
        if ($body === null || ! JsonBody::only($body, ['device']) || ! is_string($device) || preg_match(Json::UUID, $device) !== 1) {
            return JsonErrors::code(422, 'invalid');
        }
        $response = $this->messages->liveToken(Actor::fromRequest($request), $device);
        $this->count('live_token', $response->ok() ? '2xx' : intdiv($response->status, 100).'xx');
        if (! $response->ok()) {
            return JsonErrors::of($response);
        }
        Json::exact($response->json, ['token', 'expires_at'], 'live_token');
        $expires = Json::time($response->json, 'expires_at');
        $answer = ['token' => Json::string($response->json, 'token', self::TOKEN), 'expires_at' => $expires->utc()->format('Y-m-d\TH:i:s\Z')];
        Secrets::carry($request, 'live_token');

        return response()->json($answer, 200, ['Cache-Control' => 'no-store, private']);
    }

    private function count(string $proxy, string $status): void
    {
        $this->metrics->increment('doxland_web_proxy_total', ['proxy' => $proxy, 'status_class' => $status]);
    }
}
