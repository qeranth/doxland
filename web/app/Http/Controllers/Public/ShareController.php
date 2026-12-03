<?php

declare(strict_types=1);

namespace App\Http\Controllers\Public;

use App\Core\Actor;
use App\Core\CoreClient;
use App\Core\CoreFailure;
use App\Core\CoreUnavailable;
use App\Core\Data\Json;
use App\Core\Data\PasteMeta;
use App\Core\Data\Viewer;
use App\Http\Controllers\Controller;
use App\Support\Qr\QrRender;
use App\Support\SiteUrl;
use Illuminate\Http\Request;
use Illuminate\Http\Response;

final class ShareController extends Controller
{
    public function __construct(private readonly CoreClient $core) {}

    public function show(Request $request, string $id): Response
    {
        [$paste, $viewer] = $this->meta($request, $id);
        $url = SiteUrl::paste($paste->id);
        $qr = $paste->encrypted ? null : QrRender::encode($url);
        $embeddable = $viewer->embeddable && $paste->isEmbeddable();

        return response()->view('paste.qr', [
            'paste' => $paste,
            'viewer' => $viewer,
            'url' => $url,
            'unicode' => $qr?->unicode(),
            'ascii' => $qr?->ascii(),
            'clientQr' => $paste->encrypted,
            'embeddable' => $embeddable,
            'snippet' => $embeddable ? self::snippet($paste) : null,
            'noindex' => true,
        ]);
    }

    public function svg(Request $request, string $id): Response
    {
        [$paste] = $this->meta($request, $id);
        if ($paste->encrypted) {
            throw CoreFailure::notFound();
        }

        return response(QrRender::encode(SiteUrl::paste($paste->id))->svg(), 200, [
            'Content-Type' => 'image/svg+xml; charset=utf-8',
            'Content-Disposition' => 'attachment; filename="'.$paste->id.'-qr.svg"',
            'Cache-Control' => 'no-store, private',
            'Content-Security-Policy' => "default-src 'none'; frame-ancestors 'none'; sandbox",
            'X-Content-Type-Options' => 'nosniff',
        ]);
    }

    public static function snippet(PasteMeta $paste): string
    {
        $title = trim($paste->title) === '' ? $paste->id : $paste->title;
        $title = preg_replace('/[\p{Cc}\x{061C}\x{200E}\x{200F}\x{2028}-\x{202E}\x{2066}-\x{2069}]/u', '', $title) ?? $paste->id;

        return '<iframe src="'.e(SiteUrl::to('/p/'.$paste->id.'/embed')).'" title="'.e($title).'" width="100%" height="400" loading="lazy" referrerpolicy="no-referrer"></iframe>';
    }

    /** @return array{0: PasteMeta, 1: Viewer} */
    private function meta(Request $request, string $id): array
    {
        $response = $this->core->get('/pastes/'.$id.'/meta', [], Actor::fromRequest($request));
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }
        $paste = PasteMeta::fromArray(Json::object($response->json, 'paste'));
        if ($paste->id !== $id) {
            throw CoreUnavailable::malformed('paste');
        }

        return [$paste, Viewer::fromArray(Json::object($response->json, 'viewer'))];
    }
}
