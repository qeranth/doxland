@use('App\View\Format')
@extends('layouts.site')
@php
    $kind = explode('.', $action)[0];
    $done = $results !== null;
    $rows = $done ? $results : $preview;
    $wouldApply = 0;
    $wouldSkip = 0;
    foreach ($preview as $row) {
        if ($row['outcome'] === 'would_apply') {
            $wouldApply++;
        } else {
            $wouldSkip++;
        }
    }
    $targetLink = static fn (string $target): ?string => match ($kind) {
        'paste' => route('admin.pastes.show', ['id' => $target]),
        'report' => route('admin.reports.show', ['uuid' => $target]),
        'flag' => route('admin.flags.show', ['uuid' => $target]),
        default => null,
    };
    $section = match ($kind) {
        'report' => 'reports',
        'flag' => 'flags',
        default => 'pastes',
    };
    $dangerous = in_array($action, ['paste.remove', 'paste.purge'], true);
@endphp

@section('title', __('admin.bulk.title').' - '.__('admin.title'))
@section('robots', 'noindex, nofollow')

@push('scripts')
@vite('resources/ts/entries/admin.ts')
@endpush

@section('content')
<div class="panel">
@include('admin.partials.head', ['section' => $section])
<h3>{{ $done ? __('admin.bulk.results_title') : __('admin.bulk.preview_title') }}</h3>
<x-table :caption="__('admin.bulk.title')" class="kv">
<tbody>
<tr><th scope="row">{{ __('admin.bulk.action') }}</th><td>{{ __('admin.bulk.actions.'.$action) }}</td></tr>
<tr><th scope="row">{{ __('admin.bulk.targets') }}</th><td>{{ Format::number(count($targets)) }}</td></tr>
@if (($reason ?? null) !== null && $reason !== '')
<tr><th scope="row">{{ __('admin.common.reason') }}</th><td><bdi>{{ $reason }}</bdi></td></tr>
@endif
@if (($note ?? null) !== null && $note !== '')
<tr><th scope="row">{{ __('admin.common.note') }}</th><td><bdi>{{ $note }}</bdi></td></tr>
@endif
<tr><th scope="row">{{ __('admin.bulk.id') }}</th><td><code class="id">{{ $bulkId }}</code></td></tr>
<tr><th scope="row">{{ __('admin.bulk.summary') }}</th><td>@if ($done){{ __('admin.bulk.summary_done', ['applied' => Format::number((int) $applied), 'skipped' => Format::number((int) $skipped)]) }}@else{{ __('admin.bulk.summary_preview', ['applied' => Format::number($wouldApply), 'skipped' => Format::number($wouldSkip)]) }}@endif</td></tr>
</tbody>
</x-table>
@if ($done)
<x-notice type="ok">{{ __('admin.bulk.applied_notice', ['count' => Format::number((int) $applied)]) }}</x-notice>
@else
<x-notice type="info">{{ __('admin.bulk.dry_run_notice') }}</x-notice>
@endif
<x-table :rows="count($rows)" :caption="__('admin.bulk.targets')" class="stack">
<thead>
<tr>
<th scope="col" class="shrink num">{{ __('admin.bulk.columns.number') }}</th>
<th scope="col">{{ __('admin.bulk.columns.target') }}</th>
<th scope="col" class="shrink">{{ __('admin.bulk.columns.outcome') }}</th>
<th scope="col">{{ __('admin.bulk.columns.why') }}</th>
</tr>
</thead>
<tbody>
@foreach ($rows as $row)
@php($link = $targetLink($row['target']))
<tr>
<td class="num" data-label="{{ __('admin.bulk.columns.number') }}"><span class="v">{{ Format::number($loop->iteration) }}</span></td>
<td data-label="{{ __('admin.bulk.columns.target') }}"><span class="v">@if ($link !== null)<a href="{{ $link }}"><code class="wrap-any">{{ $row['target'] }}</code></a>@else<code class="wrap-any">{{ $row['target'] }}</code>@endif</span></td>
<td class="nowrap" data-label="{{ __('admin.bulk.columns.outcome') }}"><span class="v">@php($outcome = in_array($row['outcome'], ['applied', 'would_apply', 'skipped'], true) ? $row['outcome'] : 'skipped')<span class="outcome-{{ $outcome }}">[{{ __('admin.bulk.outcomes.'.$outcome) }}]</span></span></td>
<td data-label="{{ __('admin.bulk.columns.why') }}"><span class="v">@if ($row['code'] !== null && in_array($row['code'], ['invalid_transition', 'not_found', 'gone', 'forbidden', 'deadline'], true)){{ __('admin.bulk.codes.'.$row['code']) }}@elseif ($row['code'] !== null)<code>{{ $row['code'] }}</code>@else<span class="meta">-</span>@endif</span></td>
</tr>
@endforeach
</tbody>
</x-table>
@if (! $done && $wouldApply > 0)
<form method="post" action="{{ route('admin.bulk.apply', ['token' => $token]) }}" class="pform">
@csrf
<fieldset @class(['zone', 'zone-danger' => $dangerous])>
<legend><h3>{{ __('admin.bulk.confirm_title') }}</h3></legend>
<button type="submit" class="sr-only" disabled tabindex="-1" aria-hidden="true"></button>
<p class="hint">{{ __('admin.bulk.confirm_hint', ['count' => Format::number($wouldApply)]) }}</p>
<div class="fields">
<div class="after"><label class="check"><input type="checkbox" name="confirm" value="1" required>{{ __('admin.common.confirm') }}</label></div>
<div class="after acts"><x-button :danger="$dangerous" data-confirm="{{ __('admin.bulk.apply_confirm', ['count' => Format::number($wouldApply), 'action' => __('admin.bulk.actions.'.$action)]) }}">{{ __('admin.bulk.apply') }}</x-button></div>
</div>
@if ($needsReauth)
<p class="hint">{{ __('admin.common.reauth_hint') }}</p>
@endif
</fieldset>
</form>
@elseif (! $done)
<p class="empty-box">{{ __('admin.bulk.nothing') }}</p>
@endif
@unless ($done)
<p class="hint">{{ Format::rich('admin.bulk.expiry_hint', ['when' => Format::timeTag($expiresAt)]) }}</p>
@endunless
</div>
@endsection
