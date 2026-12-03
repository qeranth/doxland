@inject('languageNames', 'App\View\LanguageNames')
@props(['paste'])
@if ($paste === null || $paste->encrypted || $paste->status === 'deleted' || ($paste->kind === null && ($paste->hasPassword || $paste->isEphemeral())))
<span class="meta">-</span>
@elseif ($paste->kind === null)
<span class="meta" title="{{ __('public.kinds.pending') }}">…</span>
@elseif ($paste->kind->value === 'code')
<bdi>{{ $languageNames->name($paste->syntax) }}</bdi>
@else
{{ __('public.kinds.'.$paste->kind->value) }}
@endif
