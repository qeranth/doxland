<fieldset class="photos grp-picture" data-group-picture>
<legend>{{ __('community.groups.picture_label') }}</legend>
<input type="file" class="sr-only" accept="image/jpeg,image/png,image/webp,image/gif" tabindex="-1" data-group-picture-input>
<div class="grp-pick-row">
<ul class="ph-tiles dm-tiles grp-tile" aria-label="{{ __('community.groups.picture_label') }}" data-group-picture-tile></ul>
<button type="button" class="btn" data-group-picture-add><span class="w-set"><span data-picture-label="add" @if ($pictureShown === 'change') aria-hidden="true" @endif>[&nbsp;{{ __('community.groups.picture') }}&nbsp;]</span><span data-picture-label="change" @if ($pictureShown !== 'change') aria-hidden="true" @endif>[&nbsp;{{ __('community.groups.picture_change') }}&nbsp;]</span></span></button>
<button type="button" class="btn danger" data-group-picture-remove hidden>[&nbsp;{{ __('community.groups.picture_remove') }}&nbsp;]</button>
</div>
<p class="ph-status" role="status" aria-live="polite" data-group-picture-status></p>
</fieldset>
