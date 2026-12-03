@use('App\View\Crews')
@use('App\View\Format')
@use('App\View\NameRef')
@use('App\View\Rows')
@use('App\View\When')
@extends('layouts.site')
@php
    $crewView = Crews::from($crew ?? null);
    $crewOwner = NameRef::from($owner ?? null);
    $crewAdmins = array_values(array_filter(array_map(static fn (mixed $ref): ?NameRef => NameRef::from($ref), Rows::items($admins ?? [])), static fn (?NameRef $ref): bool => $ref !== null));
    $crewReports = is_int($reports ?? null) && $reports >= 0 ? $reports : null;
    $crewActions = [
        'reset-name' => ['label' => __('admin.crews.actions.reset_name'), 'danger' => false],
        'reset-tag' => ['label' => __('admin.crews.actions.reset_tag'), 'danger' => false],
    ];
    if ($crewView !== null) {
        $crewActions += $crewView->state === 'hidden'
            ? ['unhide' => ['label' => __('admin.crews.actions.unhide'), 'danger' => false]]
            : ['hide' => ['label' => __('admin.crews.actions.hide'), 'danger' => true]];
    }
    if (($isAdmin ?? false) === true && $crewView !== null) {
        $crewActions['remove'] = ['label' => __('admin.crews.actions.remove'), 'danger' => true];
    }
@endphp

@section('title', __('admin.crews.title').' - '.__('admin.title'))
@section('robots', 'noindex, nofollow')

@push('scripts')
@vite('resources/ts/entries/admin.ts')
@endpush

@section('content')
<div class="panel">
@include('admin.partials.head', ['section' => 'crews'])
<p class="dm-back"><a href="{{ url('/admin/crews') }}">&lt;- {{ __('admin.crews.title') }}</a></p>
@if ($crewView === null)
<p class="empty-box">{{ __('admin.crews.empty') }}</p>
@else
<h3><span dir="ltr">{{ $crewView->label() }}</span>@if ($crewView->name() !== null) <bdi dir="auto">{{ $crewView->name() }}</bdi>@endif</h3>
<x-table :caption="__('admin.crews.title')" class="kv">
<tbody>
<tr><th scope="row">{{ __('admin.crews.columns.state') }}</th><td>{{ __('admin.crews.state.'.$crewView->state) }}</td></tr>
<tr><th scope="row">{{ __('public.crew.roles.owner') }}</th><td>@if ($crewOwner !== null)<x-name :user="$crewOwner" context="admin" />@else<span class="meta">-</span>@endif</td></tr>
<tr><th scope="row">{{ __('public.crew.roles.admin') }}</th><td>@forelse ($crewAdmins as $crewAdmin)<x-name :user="$crewAdmin" context="admin" />@if (! $loop->last), @endif @empty<span class="meta">-</span>@endforelse</td></tr>
<tr><th scope="row">{{ __('admin.crews.columns.members') }}</th><td>{{ Format::number($crewView->members) }}</td></tr>
@if ($crewReports !== null)
<tr><th scope="row">{{ __('admin.nav.reports') }}</th><td>{{ Format::number($crewReports) }}</td></tr>
@endif
@if ($crewView->since !== null)
<tr><th scope="row">{{ __('admin.crews.columns.created') }}</th><td>{{ When::html($crewView->since) }}</td></tr>
@endif
<tr><th scope="row">{{ __('admin.crews.columns.description') }}</th><td><div class="crew-desc" dir="auto">{{ $crewView->description() === '' ? '-' : $crewView->description() }}</div></td></tr>
</tbody>
</x-table>
@foreach ($crewActions as $crewAction => $crewMeta)
<form method="post" action="{{ url('/admin/crews/'.$crewView->tag().'/'.$crewAction) }}" class="pform">
@csrf
<div class="fields">
@include('admin.partials.reason', ['prefix' => $crewAction])
<div class="after acts"><x-button :danger="$crewMeta['danger']">{{ $crewMeta['label'] }}</x-button></div>
</div>
</form>
@endforeach
@endif
</div>
@endsection
