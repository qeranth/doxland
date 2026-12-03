<?php

declare(strict_types=1);

namespace App\Http\Controllers\Public;

use App\Core\Actor;
use App\Core\CoreFailure;
use App\Core\Ids;
use App\Core\MediaApi;
use App\Http\Controllers\Controller;
use App\Support\Http\Images;
use App\Support\Metrics;
use Illuminate\Http\Request;
use Illuminate\Http\Response;

final class PhotoController extends Controller
{
    public function __construct(
        private readonly MediaApi $media,
        private readonly Metrics $metrics,
    ) {}

    public function held(Request $request, string $id, string $position, string $variant): Response
    {
        $image = $this->media->held(Actor::fromRequest($request), $id, Ids::position($position), $variant);
        if (! $image->ok()) {
            $this->metrics->increment('doxland_web_photos_total', ['action' => 'held', 'result' => 'refused']);

            throw $image->status === 429 ? CoreFailure::tooManyRequests(60) : CoreFailure::notFound();
        }
        $this->metrics->increment('doxland_web_photos_total', ['action' => 'held', 'result' => 'served']);

        return Images::respond($request, $image);
    }
}
