import type { Person } from './model';
export const view = (person: Person) => <span>{person.name}</span>;
