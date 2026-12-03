<?php

declare(strict_types=1);

namespace App\Http\Controllers\Public;

use App\Core\Actor;
use App\Core\CoreClient;
use App\Core\CoreFailure;
use App\Core\Data\Json;
use App\Core\Data\PasteMeta;
use App\Core\Data\Viewer;
use App\Http\Controllers\Controller;
use App\Support\Http\FormBack;
use App\Support\Http\Notices;
use App\Support\Metrics;
use App\View\Text;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\Http\Response;
use Symfony\Component\HttpFoundation\Response as BaseResponse;

final class PasteDeleteController extends Controller
{
    public function __construct(
        private readonly CoreClient $core,
        private readonly Metrics $metrics,
    ) {}

    public function confirm(Request $request, string $id): Response
    {
        $response = $this->core->get('/pastes/'.$id.'/meta', [], Actor::fromRequest($request));
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }
        $paste = PasteMeta::fromArray(Json::object($response->json, 'paste'));
        $viewer = Viewer::fromArray(Json::object($response->json, 'viewer'));
        if (! $viewer->canDelete) {
            throw CoreFailure::forbidden('delete_forbidden');
        }

        return response()->view('paste.delete', [
            'paste' => $paste,
            'byToken' => ! $viewer->isOwner,
        ]);
    }

    public function destroy(Request $request, string $id): BaseResponse|RedirectResponse
    {
        $raw = $request->request->get('delete_token');
        $token = null;
        if ($raw !== null) {
            if (! is_string($raw) || preg_match(PasteActionController::DELETE_TOKEN, trim($raw)) !== 1) {
                return $this->back($request, $id, 'delete_token_invalid');
            }
            $token = trim($raw);
        }

        $response = $this->core->post('/pastes/'.$id.'/delete', ['delete_token' => $token], Actor::fromRequest($request));
        if ($response->ok()) {
            $this->metrics->increment('doxland_web_social_total', ['action' => 'delete', 'result' => 'deleted']);
            Notices::flash($request, 'delete_done');

            return redirect()->route('home', [], 303);
        }
        $this->metrics->increment('doxland_web_social_total', ['action' => 'delete', 'result' => 'refused']);

        $code = $response->errorCode();
        if ($response->status === 403 && $code === 'delete_token_invalid') {
            return $this->back($request, $id, 'delete_token_invalid');
        }
        if ($response->status === 429) {
            return $this->back($request, $id, 'rate_limited', max(1, $response->retryAfter() ?? 60), 429);
        }

        throw CoreFailure::from($response);
    }

    private function back(Request $request, string $id, string $code, ?int $retryAfter = null, int $status = 422): BaseResponse|RedirectResponse
    {
        return FormBack::to($request, route('paste.delete', ['id' => $id]), [
            'delete_token' => Text::get('public.errors.'.$code, ['seconds' => $retryAfter ?? 0]),
        ], [], fn (): Response => $this->confirm($request, $id), $status);
    }
}
