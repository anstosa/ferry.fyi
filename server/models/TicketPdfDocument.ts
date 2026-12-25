import { DataTypes, Model } from "sequelize";

import { db } from "~/lib/db";

// map private page custody owned by native storage
export class TicketPdfDocument extends Model {
  declare id: string;
  declare source: "manual" | "direct" | "forwarded";
  declare subject: string | null;
  declare mailbox: string | null;
  declare generation: string | null;
  declare inboxSequence: string | null;
  declare sourceDigest: Buffer;
  declare pageCount: number;
  declare totalBytes: number;
  declare createdAt: Date;
}

TicketPdfDocument.init(
  {
    createdAt: {
      allowNull: false,
      field: "created_at",
      type: DataTypes.DATE,
    },
    generation: { type: DataTypes.BIGINT },
    id: { primaryKey: true, type: DataTypes.UUID },
    inboxSequence: { field: "inbox_sequence", type: DataTypes.BIGINT },
    mailbox: { type: DataTypes.TEXT },
    pageCount: {
      allowNull: false,
      field: "page_count",
      type: DataTypes.INTEGER,
    },
    source: { allowNull: false, type: DataTypes.TEXT },
    sourceDigest: {
      allowNull: false,
      field: "source_digest",
      type: DataTypes.BLOB,
    },
    subject: { type: DataTypes.STRING },
    totalBytes: {
      allowNull: false,
      field: "total_bytes",
      type: DataTypes.INTEGER,
    },
  },
  { sequelize: db, tableName: "ticket_pdf_documents", timestamps: false }
);
