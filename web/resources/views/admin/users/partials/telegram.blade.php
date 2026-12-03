@use('App\View\Format')
<h4>{{ __('admin.users.telegram.title') }}</h4>
@if ($telegramLink === null)
<p class="tag-danger">{{ __('admin.users.telegram.unavailable') }}</p>
@elseif (! $telegramLink->linked)
<p class="meta">{{ __('admin.users.telegram.not_linked') }}</p>
@else
<x-table :caption="__('admin.users.telegram.title')" class="kv">
<tbody>
<tr><th scope="row">{{ __('admin.users.telegram.handle') }}</th><td>@if ($telegramLink->username !== null)<bdi dir="ltr">{{ '@'.$telegramLink->username }}</bdi>@else<span class="meta">{{ __('account.telegram.no_username') }}</span>@endif <span class="meta">· {{ $telegramLink->hidden ? __('admin.users.telegram.hidden') : ($telegramLink->handleShown ? __('admin.users.telegram.shown') : __('admin.users.telegram.not_shown')) }}</span></td></tr>
<tr><th scope="row">{{ __('admin.users.telegram.linked') }}</th><td>@if ($telegramLink->linkedAt !== null){{ Format::timeTag($telegramLink->linkedAt) }}@endif <span class="meta">{{ __('account.telegram.methods.'.($telegramLink->method ?? 'deep_link')) }}</span></td></tr>
</tbody>
</x-table>
@endif
