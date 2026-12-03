<?php

declare(strict_types=1);

namespace App\Http\Middleware;

use App\Keyd\KeydUnavailable;
use App\Support\CsrfTokens;
use App\Support\MaskedTokens;
use App\Support\Metrics;
use App\Support\Nav\Envelope;
use App\Support\Nav\Nav;
use Closure;
use Illuminate\Foundation\Vite;
use Illuminate\Http\Request;
use Illuminate\Http\Response as HttpResponse;
use Illuminate\Routing\Route;
use Illuminate\Routing\Router;
use Symfony\Component\HttpFoundation\BinaryFileResponse;
use Symfony\Component\HttpFoundation\Response;
use Symfony\Component\HttpFoundation\StreamedResponse;
use Symfony\Component\HttpKernel\Exception\MethodNotAllowedHttpException;
use Symfony\Component\HttpKernel\Exception\NotFoundHttpException;

final readonly class MaskTokens
{
    public const ETAG_SOURCE = 'doxland.etag_source';

    public const ONE_TIME = 'doxland.one_time_tokens';

    public const CACHE_SOURCE = 'doxland.cache_source';

    public const MARKER = "\0token\0";

    public const MAX_FORMS = 64;

    public const PREFERENCE_FORMS = ['prefs.theme', 'prefs.code', 'prefs.keys', CsrfTokens::CLIENT];

    public function __construct(
        private MaskedTokens $tokens,
        private CsrfTokens $csrf,
        private Vite $vite,
        private Router $router,
        private Metrics $metrics,
    ) {}

    /** @param Closure(Request): Response $next */
    public function handle(Request $request, Closure $next): Response
    {
        $response = $next($request);
        if ($response instanceof StreamedResponse || $response instanceof BinaryFileResponse) {
            return $response;
        }
        $type = mb_strtolower((string) $response->headers->get('Content-Type', ''));
        $body = $response->getContent();
        if (! is_string($body) || $body === '' || ! (str_starts_with($type, 'text/html') || str_starts_with($type, 'application/json'))) {
            return $response;
        }
        $envelope = Nav::fragment($request) ? Envelope::parse($body) : null;
        $html = $envelope !== null && is_string($envelope['main']) ? $envelope['main'] : $body;
        $session = $request->hasSession() ? $request->session()->token() : null;
        $session = is_string($session) && $session !== '' && str_contains($html, $session) ? $session : null;
        $raws = array_values(array_filter($this->tokens->registered(), static fn (string $raw): bool => str_contains($html, $raw)));
        if ($session === null && $raws === []) {
            return $response;
        }
        $source = str_replace([...($session === null ? [] : [$session]), ...$raws], self::MARKER, $html);
        $nonce = $this->vite->cspNonce();
        if (is_string($nonce) && $nonce !== '') {
            $source = str_replace($nonce, PageCache::PLACEHOLDER, $source);
        }
        if ($envelope !== null) {
            $source = json_encode(array_replace($envelope, ['main' => $source]), Envelope::FLAGS);
        }
        $guest = $session !== null && StartSession::isEphemeral($request);
        if ($guest && $raws === []) {
            $request->attributes->set(self::CACHE_SOURCE, $source);
        }
        $request->attributes->set(self::ETAG_SOURCE, $guest ? self::guestEtagSource($source) : hash('sha256', $source));
        if ($this->tokens->hasOneTime() && $raws !== []) {
            $request->attributes->set(self::ONE_TIME, true);
        }
        foreach ($raws as $raw) {
            $html = self::each($html, $raw, static fn (): string => MaskedTokens::mask($raw));
        }
        if ($session !== null) {
            $html = $guest ? $this->bindForms($html, $session, $request->getSchemeAndHttpHost()) : self::each($html, $session, static fn (): string => MaskedTokens::mask($session));
        }
        $body = $envelope === null ? $html : json_encode(array_replace($envelope, ['main' => $html]), Envelope::FLAGS);
        $original = $response instanceof HttpResponse ? $response->original : null;
        $response->setContent($body);
        if ($response instanceof HttpResponse) {
            $response->original = $original;
        }

        return $response;
    }

    public static function guestEtagSource(string $source): string
    {
        return hash('sha256', $source."\0day\0".intdiv(time(), CsrfTokens::TTL));
    }

    public function bindGuestForms(string $body, string $origin): string
    {
        return $this->bindForms($body, self::MARKER, $origin);
    }

    public function bindGuestEnvelope(string $body, string $origin): ?string
    {
        return Envelope::mapMain($body, fn (string $main): string => $this->bindForms($main, self::MARKER, $origin));
    }

    /** @param Closure(): string $replacement */
    public static function each(string $body, string $needle, Closure $replacement): string
    {
        $out = '';
        $offset = 0;
        $length = mb_strlen($needle, '8bit');
        while (($position = mb_strpos($body, $needle, $offset, '8bit')) !== false) {
            $out .= mb_substr($body, $offset, $position - $offset, '8bit').$replacement();
            $offset = $position + $length;
        }

        return $out.mb_substr($body, $offset, null, '8bit');
    }

    private function bindForms(string $body, string $marker, string $origin): string
    {
        $forms = [];
        if (preg_match_all('/<form\b[^>]*>/i', $body, $opens, PREG_OFFSET_CAPTURE) !== false) {
            foreach (array_slice($opens[0], 0, self::MAX_FORMS) as [$tag, $start]) {
                $end = mb_stripos($body, '</form>', $start, '8bit');
                $forms[] = [$start, $end === false ? mb_strlen($body, '8bit') : $end, $this->formName($tag, $origin)];
            }
        }
        $names = [];
        $out = '';
        $offset = 0;
        $length = mb_strlen($marker, '8bit');
        while (($position = mb_strpos($body, $marker, $offset, '8bit')) !== false) {
            $name = CsrfTokens::CLIENT;
            foreach ($forms as [$start, $end, $form]) {
                if ($position > $start && $position < $end) {
                    $name = $form;
                }
            }
            $names[$name] ??= $this->issue($name);
            $out .= mb_substr($body, $offset, $position - $offset, '8bit').($names[$name] === '' ? '' : MaskedTokens::mask($names[$name]));
            $offset = $position + $length;
        }

        return $out.mb_substr($body, $offset, null, '8bit');
    }

    private function issue(string $name): string
    {
        try {
            return $this->csrf->issue($name);
        } catch (KeydUnavailable $exception) {
            if (! in_array($name, self::PREFERENCE_FORMS, true)) {
                throw $exception;
            }
            $this->metrics->degraded('keyd', 'csrf_issue', $exception);

            return '';
        }
    }

    private function formName(string $tag, string $origin): string
    {
        if (preg_match('/\saction\s*=\s*"([^"]*)"/i', $tag, $match) !== 1) {
            return 'none';
        }
        $path = parse_url(html_entity_decode($match[1], ENT_QUOTES | ENT_HTML5), PHP_URL_PATH);
        if (! is_string($path) || $path === '' || mb_strlen($path, '8bit') > 512) {
            return 'none';
        }
        try {
            $route = $this->router->getRoutes()->match(Request::create($origin.$path, 'POST'));
        } catch (NotFoundHttpException|MethodNotAllowedHttpException) {
            return 'none';
        }
        $name = $route instanceof Route ? $route->getName() : null;

        return is_string($name) && preg_match(CsrfTokens::FORM, $name) === 1 ? $name : 'none';
    }
}
