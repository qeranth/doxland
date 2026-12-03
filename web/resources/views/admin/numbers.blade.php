@extends('layouts.site')

@section('title', __('admin.dashboard.title').' - '.__('admin.title'))
@section('robots', 'noindex, nofollow')

@push('scripts')
@vite('resources/ts/entries/admin.ts')
@endpush

@section('content')
<div class="panel">
@include('admin.partials.head', ['section' => 'numbers'])
@php
    $admin = ($isAdmin ?? false) === true;
    $groups = [
        'queues' => [
            ['label' => __('admin.dashboard.open_reports'), 'value' => $stats->openReports, 'href' => route('admin.reports'), 'alert' => true],
            ['label' => __('admin.dashboard.open_flags'), 'value' => $stats->openFlags, 'href' => route('admin.flags'), 'alert' => true],
            ['label' => __('admin.dashboard.open_appeals'), 'value' => $stats->openAppeals, 'href' => route('admin.appeals'), 'alert' => true],
        ],
        'moderation' => [
            ['label' => __('admin.dashboard.active_bans'), 'value' => $stats->activeBans, 'href' => $admin ? route('admin.bans') : null],
            ['label' => __('admin.dashboard.blocked_hashes'), 'value' => $stats->blockedHashes, 'href' => $admin ? route('admin.blocklist') : null],
        ],
        'content' => [
            ['label' => __('admin.dashboard.active_pastes'), 'value' => $stats->activePastes, 'href' => route('admin.pastes.status', ['status' => 'active'])],
            ['label' => __('admin.dashboard.pastes_24h'), 'value' => $stats->pastesLast24h],
            ['label' => __('admin.dashboard.hidden_pastes'), 'value' => $stats->hiddenPastes, 'href' => route('admin.pastes.status', ['status' => 'hidden'])],
            ['label' => __('admin.dashboard.removed_pastes'), 'value' => $stats->removedPastes, 'href' => route('admin.pastes.status', ['status' => 'removed'])],
            ['label' => __('admin.dashboard.hidden_collections'), 'value' => $stats->hiddenCollections, 'href' => route('admin.collections.status', ['status' => 'hidden'])],
        ],
        'people' => [
            ['label' => __('admin.dashboard.users_total'), 'value' => $users['total'] ?? null, 'href' => route('admin.users')],
            ['label' => __('admin.dashboard.users_recent'), 'value' => $users['recent'] ?? null],
            ['label' => __('admin.dashboard.users_staff'), 'value' => $users['staff'] ?? null],
            ['label' => __('admin.dashboard.users_banned'), 'value' => $users['banned'] ?? null],
        ],
    ];
    $up = $scanner === 'up';
@endphp
<h3>{{ __('admin.dashboard.title') }}</h3>
<div class="stats">
@foreach ($groups as $group => $rows)
<section class="stat" aria-labelledby="stat-{{ $group }}">
<h3 id="stat-{{ $group }}">{{ __('admin.dashboard.'.$group) }}</h3>
@include('admin.partials.bars', ['caption' => __('admin.dashboard.'.$group), 'rows' => $rows, 'width' => 24])
</section>
@endforeach
</div>
<section class="stat" aria-labelledby="stat-services">
<h3 id="stat-services">{{ __('admin.dashboard.services') }}</h3>
<x-table :caption="__('admin.dashboard.services')" class="kv">
<tbody>
<tr><th scope="row">{{ __('admin.dashboard.scanner') }}</th><td><span @class(['svc', 'notice-ok' => $up, 'tag-danger' => ! $up])>[&nbsp;{{ $up ? __('admin.dashboard.scanner_up') : __('admin.dashboard.scanner_down') }}&nbsp;]</span> <span class="meta">{{ $up ? __('admin.dashboard.scanner_up_hint') : __('admin.dashboard.scanner_down_hint') }}</span></td></tr>
</tbody>
</x-table>
</section>
<p class="hint">{{ __('admin.dashboard.scale') }}</p>
</div>
@endsection
