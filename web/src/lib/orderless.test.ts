import { describe, expect, it } from 'vitest';
import { fold, highlight, orderless } from './orderless';

const items = [
  { label: 'Théano Papadopoulou', search: 'theano' },
  { label: 'La vente aux enchères', search: 'encheres' },
  { label: 'Retour à la demeure', search: 'retour-a-la-demeure' },
  { label: 'La maison de la Peyre', search: 'maison-de-la-peyre' },
  { label: 'Commissariat de Meudon', search: 'commissariat-meudon police' },
];
const labels = (q: string) => orderless(q, items).map((r) => r.item.label);

describe('orderless', () => {
  it('folds case and accents', () => {
    expect(fold('Théano').text).toBe('theano');
    expect(labels('THEANO')).toEqual(['Théano Papadopoulou']);
    expect(labels('enchères')).toEqual(['La vente aux enchères']);
  });

  it('matches every component, in any order', () => {
    expect(labels('peyre maison')).toEqual(['La maison de la Peyre']);
    expect(labels('la de')).toEqual(['La maison de la Peyre', 'Retour à la demeure']); // prefix first
    expect(labels('maison nope')).toEqual([]);
  });

  it('searches hidden fields after the label', () => {
    expect(labels('police')).toEqual(['Commissariat de Meudon']);
    expect(labels('de')).toEqual([
      'Retour à la demeure', // all match in the label: shorter first
      'La maison de la Peyre',
      'Commissariat de Meudon',
    ]);
  });

  it('supports regexps and dispatchers', () => {
    expect(labels('^la')).toEqual(['La vente aux enchères', 'La maison de la Peyre']);
    expect(labels('la !maison')).toEqual(['La vente aux enchères', 'Retour à la demeure']);
    expect(labels('~cmsrt')).toEqual(['Commissariat de Meudon']);
    expect(labels('=^la')).toEqual([]);
    expect(labels('[')).toEqual([]); // invalid regexp: literal only
  });

  it('highlights in original indices', () => {
    const [r] = orderless('theano', items);
    expect(highlight(r.item.label, r.ranges)).toBe('<mark>Théano</mark> Papadopoulou');
    const [m] = orderless('peyre maison', items);
    expect(highlight(m.item.label, m.ranges)).toBe('La <mark>maison</mark> de la <mark>Peyre</mark>');
  });

  it('keeps everything on an empty query', () => {
    expect(orderless('  ', items)).toHaveLength(items.length);
  });
});
